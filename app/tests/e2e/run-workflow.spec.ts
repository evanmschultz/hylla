import { expect, test } from "@playwright/test";

import { installTauriStub } from "./tauri-stub";

/**
 * Starting a workflow FROM THE FIRST SCREEN.
 *
 * THE REACH IS THE POINT. Before this, nothing in the app could begin a run, and on a
 * desktop-width first screen nothing could even open the graph or the board — those entries render
 * only inside the compact drawer (`App.tsx`, `PhoneDrawerSection` behind `compact`). So this spec
 * starts at `/`, never at a feature URL, and gets everywhere by keyboard.
 *
 * WHAT IT PROVES: the palette reaches "Run a workflow", the dialog renders, it BUILDS the mint
 * command from the scope that was typed, and Run stays refused until every field it needs is
 * present.
 *
 * WHAT IT DELIBERATELY DOES NOT ASSERT, and why: the workspace shell only mounts with a Tauri
 * bridge ({@link installTauriStub}), and with that bridge present the Hylla client takes the TAURI
 * transport — so pressing Run here reaches a stub, not the devserver. Asserting an outcome would be
 * asserting the stub. The real leg is proven by the narrow instrument instead:
 * `crates/hylla-fe-api/tests/workflow_start.rs` drives a real declared workflow under a real minted
 * capability against a real settings/audit/work db, to its declared gate and onto the board
 * (HYLLA.md §9: Playwright is for what renders).
 */

const WORKFLOW_ID = "e2e-run-workflow-4c71";
const ARTIFACT_ID = "github.com/hylla/e2e-run-workflow";
const BRANCH = "operator/e2e-branch";
const SNAPSHOT = "907";

/** The palette's shortcut resolves per platform, so try the spellings rather than pin one. */
async function openPalette(page: import("@playwright/test").Page) {
  for (const combo of ["ControlOrMeta+p", "Control+p", "Meta+p"]) {
    await page.keyboard.press(combo);
    const box = page.getByPlaceholder(/command/i).first();
    if (await box.isVisible().catch(() => false)) return box;
    await box.waitFor({ timeout: 2500 }).catch(() => {});
    if (await box.isVisible().catch(() => false)) return box;
  }
  throw new Error("the command palette did not open on any mod+P");
}

test.describe("run a workflow from the first screen", () => {
  test("the palette reaches the dialog, which builds the mint command and gates Run", async ({
    page,
  }) => {
    await installTauriStub(page);
    await page.goto("/");
    await page.waitForLoadState("networkidle");
    // The first screen, never a feature URL.
    await expect(page).toHaveURL(/\/(index\.html)?$/);
    await expect(page.locator("#root")).not.toBeEmpty();

    const palette = await openPalette(page);
    await palette.fill("Run a workflow");
    await page.getByRole("option", { name: "Run a workflow" }).click();

    const dialog = page.getByTestId("run-workflow-dialog");
    await expect(dialog).toBeVisible();

    // Nothing to mint yet: the line says so rather than rendering a half-built command.
    await expect(page.getByTestId("run-workflow-mint-command")).toHaveText(
      /Fill in the four fields/,
    );
    await expect(page.getByTestId("run-workflow-copy-mint")).toBeDisabled();
    await expect(page.getByTestId("run-workflow-submit")).toBeDisabled();

    await page.getByTestId("run-workflow-id").fill(WORKFLOW_ID);
    await page.getByTestId("run-workflow-artifact").fill(ARTIFACT_ID);
    await page.getByTestId("run-workflow-branch").fill(BRANCH);
    await page.getByTestId("run-workflow-snapshot").fill(SNAPSHOT);

    // BUILT from what was typed — the developer never retypes the tuple, which is the only thing
    // stopping the mint and the run disagreeing about scope.
    await expect(page.getByTestId("run-workflow-mint-command")).toHaveText(
      `hylla capability mint ${WORKFLOW_ID} --artifact-id ${ARTIFACT_ID} --branch ${BRANCH} --snapshot ${SNAPSHOT}`,
    );
    await expect(page.getByTestId("run-workflow-copy-mint")).toBeEnabled();

    // A seed is present and is an integer: the runtime refuses a run with none, and a compiled one
    // would pin every run on this install to a single replay identity.
    const seed = await page.getByTestId("run-workflow-seed").inputValue();
    expect(seed).not.toBe("");
    expect(Number.isInteger(Number(seed))).toBe(true);

    // The scope alone does not make it runnable: a token is the authority, and it is the one thing
    // this surface will never mint.
    await expect(page.getByTestId("run-workflow-submit")).toBeDisabled();
    await page
      .getByTestId("run-workflow-capability")
      .fill("00000000-0000-4000-8000-000000000000");
    await expect(page.getByTestId("run-workflow-submit")).toBeEnabled();
  });

  test("every field and the Run button stay reachable at the narrow breakpoint", async ({
    page,
  }) => {
    await installTauriStub(page);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto("/");
    await page.waitForLoadState("networkidle");

    const palette = await openPalette(page);
    await palette.fill("Run a workflow");
    await page.getByRole("option", { name: "Run a workflow" }).click();
    await expect(page.getByTestId("run-workflow-dialog")).toBeVisible();

    // Every input the form needs, at 390px. A field that collapses here is a field nobody on a
    // phone-width window can fill.
    for (const id of [
      "run-workflow-id",
      "run-workflow-artifact",
      "run-workflow-branch",
      "run-workflow-snapshot",
      "run-workflow-seed",
      "run-workflow-capability",
    ]) {
      const box = await page.getByTestId(id).boundingBox();
      expect(box, `${id} has no box at 390px`).not.toBeNull();
      expect(box?.width ?? 0, `${id} collapsed at 390px`).toBeGreaterThan(80);
    }

    // The dialog scrolls rather than clipping its own submit: Run must be reachable.
    await page
      .getByTestId("run-workflow-dialog")
      .evaluate((el) => {
        el.scrollTop = el.scrollHeight;
      });
    const run = await page.getByTestId("run-workflow-submit").boundingBox();
    expect(run, "Run has no box at 390px").not.toBeNull();
    expect(run?.height ?? 0).toBeGreaterThan(0);
  });
});
