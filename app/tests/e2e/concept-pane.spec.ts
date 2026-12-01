import { pressOn } from "./press-on";
import { expect, type Locator, type Page, test } from "./protocol-capture";

/**
 * The concept pane renders, navigates, and COVERS NOTHING — at every viewport
 * this suite declares.
 *
 * WHY THE OVERLAP HALF EXISTS. Three prior attempts at this surface died on
 * occlusion, twice measured: one panel covered the search pane and four HUD
 * counter rows, its replacement was a full-window sheet that covered more. A
 * screenshot proves that only to whoever opens it, so the geometry is asserted
 * here from `getBoundingClientRect` and fails on any intersection.
 *
 * WHERE IT IS. The graph lays itself out by its own width
 * (`src/features/graph/graphLayout.ts`). In the narrow band (768 here) every
 * box sits behind a button of the bar at the top and one is open at a time,
 * so the pane is opened from its button first, and the status box, opened
 * from its own button, closes it. The search assertions stay scoped to the
 * CONCEPT PANE's box.
 *
 * Runs against the live devserver seeded by `playwright.config.ts`
 * (`--seed-concepts fixtures/e2e-seed-concepts.json`), never a standalone Vite.
 */

const GRAPH_URL =
  "/graph.html?artifact_id=hylla-fixture%2Fe2e-seed&branch=main";

/** The surfaces the concept pane is forbidden to touch, by testid: in the
 * narrow and phone bands the bar too, whose buttons stay in reach while a box
 * is open under it. */
const MUST_STAY_CLEAR = [
  "search-pane",
  "graph-hud",
  "graph-legend",
  "artifact-pane",
  "graph-bar",
] as const;

/** Every HUD counter row a prior attempt hid. */
const HUD_ROWS = [
  "graph-rendered-count",
  "graph-visible-count",
  "graph-folded-count",
  "graph-hidden-count",
  "graph-not-drawn",
  "graph-selection",
] as const;

interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** True when two rectangles share any pixel. Touching edges do not count. */
function intersects(a: Box, b: Box): boolean {
  return (
    a.x < b.x + b.width &&
    b.x < a.x + a.width &&
    a.y < b.y + b.height &&
    b.y < a.y + a.height
  );
}

/** Opens a box from the narrow band's bar; no bar, nothing to open. */
async function openFromBar(page: Page, box: string): Promise<boolean> {
  const button = page.getByTestId(`graph-bar-${box}`);
  if ((await button.count()) === 0) return false;
  if ((await button.getAttribute("aria-expanded")) !== "true")
    await button.click();
  return true;
}

async function boxOf(locator: Locator): Promise<Box | null> {
  if ((await locator.count()) === 0) return null;
  if (!(await locator.isVisible())) return null;
  return await locator.boundingBox();
}

// Serial, and well past the default 30s: the pane mounts inside GraphCanvas,
// so every test first pays bootstrap plus the chunked graphology build, and
// three parallel workers against one write-serialized devserver turn that wait
// into the whole budget. Measured: the default timeout is consumed by
// `beforeEach` alone under load, which surfaces as `locator.count()` hanging
// rather than as the wait it actually is.
test.describe.configure({ mode: "serial", timeout: 120_000 });

test.describe("concept pane (live devserver, seeded concepts)", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto(GRAPH_URL);
    // The pane mounts inside GraphCanvas, so waiting on it also waits out
    // bootstrap + the chunked graphology build.
    await expect(page.getByTestId("concept-pane")).toBeAttached({
      timeout: 60_000,
    });
    await openFromBar(page, "concepts");
    await expect(page.getByTestId("concept-pane")).toBeVisible();
  });

  test("lists the seeded groups by name, never by slug or the reserved word", async ({
    page,
  }) => {
    const rows = page.getByTestId("concept-row");
    await expect(rows).toHaveCount(3);
    await expect(rows.filter({ hasText: "Money in minor units" })).toHaveCount(
      1,
    );
    await expect(
      rows.filter({ hasText: "Proportional reduction" }),
    ).toHaveCount(1);
    await expect(rows.filter({ hasText: "Stock shortfall" })).toHaveCount(1);

    // "community" denotes topological detection, which does not ship. It must
    // not reach a surface a person reads.
    const text = (await page.getByTestId("concept-pane").textContent()) ?? "";
    expect(text.toLowerCase()).not.toContain("communit");
    // Rows are labelled from the slug in words; the raw slug and the served
    // summary sentence are not shown.
    expect(text).not.toContain("money-in-minor-units");
    expect(text).not.toContain("Money is carried as whole minor units");
  });

  test("every aria-controls names an element that exists", async ({ page }) => {
    const dangling = await page.evaluate(() =>
      [...document.querySelectorAll("[aria-controls]")]
        .map((el) => el.getAttribute("aria-controls") ?? "")
        .filter((id) => document.getElementById(id) === null),
    );
    expect(dangling, "aria-controls values with no target in the DOM").toEqual(
      [],
    );
  });

  test("expands a group and navigates from it to a member", async ({
    page,
  }) => {
    const row = page.getByTestId("concept-row").filter({
      hasText: "Money in minor units",
    });
    const press = row.locator("[data-fold-press]");
    await expect(press).toHaveAttribute("aria-expanded", "false");
    // Its name opens it, not only its arrow.
    await pressOn(page, row.getByText("Money in minor units"));
    await expect(press).toHaveAttribute("aria-expanded", "true");

    // Scoped through the row's OWN aria-controls, never `getByTestId` across
    // the pane: every group's list is rendered (hidden when collapsed, so the
    // id always resolves), so an unscoped locator collects all 11 members.
    const listId = await press.getAttribute("aria-controls");
    expect(listId).not.toBeNull();
    const members = page
      .locator(`[id="${listId}"]`)
      .getByTestId("concept-member");
    // `fixtures/e2e-seed-concepts.json` declares five for this concept.
    await expect(members).toHaveCount(5);

    const target = await members.first().getAttribute("data-node-id");
    expect(target).not.toBeNull();
    await members.first().click();
    // Selection is the observable that says navigation happened — the HUD
    // prints it, which is also how a person sees it.
    await expect(page.getByTestId("graph-selection")).toContainText(
      target as string,
    );
  });

  test("covers no other surface, collapsed or expanded", async ({ page }) => {
    // In the bar the status box is a box of its own: opening it closes this
    // one, so its disclosure is never under the pane.
    const inBar = (await page.getByTestId("graph-bar").count()) > 0;
    // The HUD's height moves: "laying out…" adds a row while a layout runs,
    // and its disclosure opens in flow. The running-layout row is
    // timing-bound; the open disclosure is the deterministic worst case.
    for (const phase of [
      "collapsed",
      "expanded",
      "hud-disclosure-open",
    ] as const) {
      if (inBar && phase === "hud-disclosure-open") continue;
      if (phase === "expanded") {
        await page.getByTestId("concept-row").first().click();
      }
      if (phase === "hud-disclosure-open") {
        const why = page.getByTestId("graph-not-drawn-detail");
        await pressOn(page, why.getByText("Why not drawn?"));
        await expect(why.locator("[data-fold-press]")).toHaveAttribute(
          "aria-expanded",
          "true",
        );
      }
      const pane = await boxOf(page.getByTestId("concept-pane"));
      expect(pane, "the concept pane has a box").not.toBeNull();

      for (const testid of MUST_STAY_CLEAR) {
        const other = await boxOf(page.getByTestId(testid));
        if (other === null) continue; // hidden at this viewport — nothing to cover
        expect(
          intersects(pane as Box, other),
          `${phase}: concept pane ${JSON.stringify(pane)} overlaps ${testid} ${JSON.stringify(other)}`,
        ).toBe(false);
      }
    }
  });

  test("leaves every HUD counter row readable", async ({ page }) => {
    await page.getByTestId("concept-row").first().click();
    // In the bar the rows are in the status box, which opens alone.
    await openFromBar(page, "status");
    const pane = await boxOf(page.getByTestId("concept-pane"));
    for (const testid of HUD_ROWS) {
      const row = page.getByTestId(testid);
      await expect(row, `${testid} is on screen`).toBeVisible();
      const box = await row.boundingBox();
      if (pane === null) continue;
      expect(
        intersects(pane, box as Box),
        `concept pane overlaps HUD row ${testid}`,
      ).toBe(false);
    }
  });

  test("keeps the search input usable with concepts expanded", async ({
    page,
  }) => {
    await page.getByTestId("concept-row").first().click();
    // Reachable and typable is the property; the pane must not sit over it.
    const input = page.getByTestId("search-input");
    await input.fill("cents");
    await expect(input).toHaveValue("cents");
  });

  test("reads at this viewport", async ({ page }, testInfo) => {
    await page.getByTestId("concept-row").first().click();
    await page.screenshot({
      path: `.playwright-mcp/concept-pane-${testInfo.project.name}.png`,
    });
  });
});
