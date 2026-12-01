import { BACKEND_ADDR, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { pressOn } from "./press-on";
import { expect, type Page, test } from "./protocol-capture";
import { makeStandaloneRepo, type StandaloneRepo } from "./standalone-repo";

/**
 * Ingest has NO trust gate at MVP; the form says not to ingest untrusted code
 * instead, because that warning is the only control at the point of use.
 * Drives the real {@link IngestLauncher} on `/graph.html` against the LIVE
 * devserver (never a binding-less build).
 *
 * CORS: same passthrough as graph-data.spec — real backend bytes + added ACAO.
 */

const BACKEND = BACKEND_ADDR;
const GRAPH_URL = "/graph.html";

/** Installs a CORS passthrough for the devserver — real request, +ACAO header. */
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

test.describe("ingest needs no trust (live devserver)", () => {
  /** The tree a test made, removed after it however it ended. */
  let made: StandaloneRepo | undefined;
  test.afterEach(async ({ page }) => {
    made?.remove();
    made = undefined;
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("the form warns against untrusted code, the reason one click away", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors = collectBrowserErrors(page);
    await page.goto(GRAPH_URL);
    await openIngest(page);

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
    // Its words open it, not only its arrow.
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
    made = makeStandaloneRepo("no-trust-gate");
    const repo = made.path;

    await page.addInitScript(() => {
      const fetch = window.fetch.bind(window);
      let consumed = 0;
      Object.assign(window, { __choicesConsumed: () => consumed });
      window.fetch = async (...args) => {
        const response = await fetch(...args);
        if (new URL(response.url).pathname === "/ingest_choices") {
          const text = response.text.bind(response);
          response.text = async () => {
            const body = await text();
            consumed += 1;
            return body;
          };
        }
        return response;
      };
    });
    let releaseChoices!: () => void;
    let choicesCount = 0;
    let choicesHeld = false;
    let choicesDelivered = false;
    const gate = new Promise<void>((resolve) => {
      releaseChoices = resolve;
    });
    await page.route(
      backendRoute("/ingest_choices(?:\\?|$)"),
      async (route) => {
        if (route.request().method() !== "GET") {
          await route.fallback();
          return;
        }
        choicesCount += 1;
        const ordinal = choicesCount;
        const response = await route.fetch();
        expect(response.ok()).toBe(true);
        if (ordinal === 1) {
          choicesHeld = true;
          await gate;
        }
        await route.fulfill({ response });
        if (ordinal === 1) choicesDelivered = true;
      },
    );
    try {
      await page.goto(GRAPH_URL);
      await openIngest(page);
      await expect(page.getByTestId("ingest-repo-input")).toBeVisible({
        timeout: 30_000,
      });
      await expect.poll(() => choicesCount).toBe(2);
      await expect.poll(() => choicesHeld).toBe(true);
      const type = page.getByTestId("ingest-type");
      const prompt = page.getByTestId("ingest-prompt-set");
      await page.getByTestId("ingest-repo-input").fill(repo);
      await type.selectOption("code");
      await prompt.selectOption("default");
      await expect(type).toHaveValue("code");
      await expect(prompt).toHaveValue("default");
      releaseChoices();
      await expect.poll(() => choicesDelivered).toBe(true);
      await page.waitForFunction(
        () => Reflect.get(window, "__choicesConsumed")() === 2,
      );
      await page.evaluate(
        () =>
          new Promise<void>((resolve) => {
            requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
          }),
      );
      await expect(type).toHaveValue("code");
      await expect(prompt).toHaveValue("default");
      await page.getByTestId("ingest-submit").click();

      await expect(page.getByTestId("ingest-status")).toContainText(
        "Ingested",
        {
          timeout: 60_000,
        },
      );
      await expect(page.getByTestId("trust-dialog")).toHaveCount(0);
      expect(trustCalls, trustCalls.join("\n")).toHaveLength(0);

      const rows = (await (
        await page.request.get(`http://${BACKEND}/trust_list`)
      ).json()) as { path: string }[];
      expect(rows.some((r) => r.path === repo)).toBe(false);
    } finally {
      releaseChoices();
      await page.unrouteAll({ behavior: "wait" });
    }
  });
});
