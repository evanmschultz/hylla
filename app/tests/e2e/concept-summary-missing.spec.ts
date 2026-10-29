import { expect, test } from "./protocol-capture";

/**
 * A concept with no grounded summary is bad stored data, and the graph page
 * says which concept, in a `[role="alert"]` a person can read.
 *
 * The devserver serves an in-memory corpus whose concepts are minted through
 * the production submission handler, which refuses a blank summary, so no
 * request can put one there. The response is therefore answered here, with the
 * exact status and body the backend sends: `hylla-fe-api`'s
 * `graph_view_names_a_concept_with_no_grounded_summary` holds that half against
 * real storage. Everything else on the page is the live devserver's.
 */

const GRAPH_URL =
  "/graph.html?artifact_id=hylla-fixture%2Fe2e-seed&branch=main";

const CONCEPT_ID = "__corpus__@concepts/money-in-minor-units";
const REFUSAL = `concept \`${CONCEPT_ID}\` has no grounded summary`;

/** Where a run leaves its screenshot, for a person to read. */
const SHOT = process.env.HYLLA_E2E_SHOT_DIR;

test("the graph page names a concept that has no grounded summary", async ({
  page,
}, testInfo) => {
  test.skip(
    testInfo.project.name !== "desktop-1280x800",
    "one viewport: the subject is the refusal's words",
  );
  await page.route("**/graph_view", (route) =>
    route.fulfill({
      status: 500,
      contentType: "application/json",
      body: JSON.stringify({ error: REFUSAL }),
    }),
  );
  await page.goto(GRAPH_URL);

  const alert = page.getByRole("alert");
  await expect(alert).toBeVisible({ timeout: 60_000 });
  // The backend's own words, never the status, the route or the JSON around them.
  await expect(alert).toContainText(REFUSAL);
  await expect(alert).not.toContainText("/graph_view");
  await expect(alert).not.toContainText("{");
  if (SHOT) {
    await page.screenshot({
      path: `${SHOT}/concept-summary-missing-${process.env.HYLLA_E2E_SHOT_TAG ?? "run"}.png`,
    });
  }
});
