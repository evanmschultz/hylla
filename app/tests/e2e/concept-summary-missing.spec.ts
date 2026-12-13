import { pressOn } from "./press-on";
import { expect, test } from "./protocol-capture";

/**
 * A concept with no grounded summary yet never takes the graph page down: the
 * page draws, shows no alert, and the concept's row says its summary is not
 * finished.
 *
 * The devserver serves an in-memory corpus whose concepts are minted through
 * the production submission handler, which refuses a blank summary, so no
 * request can put one there. The live response is therefore changed here into
 * the shape the backend sends for such a concept: `summary` empty and
 * `summary_missing` true. `hylla-fe-api`'s
 * `graph_view_draws_every_node_beside_a_concept_with_no_grounded_summary`
 * holds that half against real storage.
 */

const GRAPH_URL =
  "/graph.html?artifact_id=hylla-fixture%2Fe2e-seed&branch=main";

const SLUG = "money-in-minor-units";

/** Where a run leaves its screenshot, for a person to read. */
const SHOT = process.env.HYLLA_E2E_SHOT_DIR;

test.afterEach(async ({ page }) => {
  await page.unrouteAll({ behavior: "ignoreErrors" });
});

test("the graph page draws a concept that has no summary yet, and says so on its row", async ({
  page,
}, testInfo) => {
  test.skip(
    testInfo.project.name !== "desktop-1280x800",
    "one viewport: the subject is the page staying up",
  );
  await page.route("**/graph_view", async (route) => {
    if (route.request().method() !== "POST") return route.fallback();
    const response = await route.fetch();
    if (!response.ok()) return route.fallback();
    const view = (await response.json()) as {
      concept_groups: {
        slug: string;
        summary: string;
        summary_missing: boolean;
      }[];
    };
    for (const group of view.concept_groups) {
      if (group.slug === SLUG) {
        group.summary = "";
        group.summary_missing = true;
      }
    }
    await route.fulfill({ response, json: view });
  });
  await page.goto(GRAPH_URL);

  const pane = page.getByTestId("concept-pane");
  await expect(pane).toBeAttached({ timeout: 60_000 });
  const bar = page.getByTestId("graph-bar-concepts");
  if (
    (await bar.count()) > 0 &&
    (await bar.getAttribute("aria-expanded")) !== "true"
  )
    await bar.click();
  await expect(pane).toBeVisible();
  await expect(page.getByText("Graph unavailable")).toHaveCount(0);
  await expect(page.getByRole("alert")).toHaveCount(0);

  const row = page.getByTestId("concept-row").filter({
    hasText: "Money in minor units",
  });
  await pressOn(page, row.getByText("Money in minor units"));
  await expect(pane.getByTestId("concept-summary-missing")).toHaveText(
    "No summary yet.",
  );
  if (SHOT) {
    await page.screenshot({
      path: `${SHOT}/concept-summary-missing-${process.env.HYLLA_E2E_SHOT_TAG ?? "run"}.png`,
    });
  }
});
