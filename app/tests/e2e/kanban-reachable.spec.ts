import { expect, test } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { installTauriShellBridge } from "./tauri-shell-bridge";

/**
 * `kanban.spec.ts` navigates straight to `kanban.html`, which proves the board
 * renders and proves nothing about a person being able to FIND it. This one
 * starts on the first screen and never calls `goto` on a kanban URL: the only
 * navigation is the one a user performs.
 */

const FIRST_SCREEN = "/";

/** The palette entry under test — the desktop's route to the board. */
const KANBAN_COMMAND = "Open the board";

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** Every `hylla_*` command `KanbanPage` can issue, mapped to its HTTP route. */
const KANBAN_ROUTES = {
  hylla_kanban_board: "GET /kanban_board",
  hylla_workflow_events: "GET /workflow_events",
  hylla_card_answer: "POST /card_answer",
};

test.describe("the kanban is reachable from the app's first screen", () => {
  test("command palette opens the kanban with the board mounted", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    await installTauriShellBridge(page, BACKEND, KANBAN_ROUTES);
    const consoleErrors = collectBrowserErrors(page);

    // Screenshots go to disk by PATH, not an in-memory body: a passing test
    // drops body attachments under the `list` reporter, and a surface nobody
    // can look at afterwards is not evidence (HYLLA.md Rule Zero 3).
    const shot = async (name: string) => {
      const file = testInfo.outputPath(`${name}.png`);
      await page.screenshot({ path: file });
      await testInfo.attach(name, { path: file, contentType: "image/png" });
    };

    await page.goto(FIRST_SCREEN);
    await expect(page.locator("#root")).not.toBeEmpty();
    await shot("1-first-screen");

    // The board must be ABSENT before the user acts, or the run proves nothing
    // about the navigation that follows.
    await expect(page.locator('[data-feature-surface="kanban"]')).toHaveCount(
      0,
    );

    // The visible affordance a person actually clicks, not a shortcut they must
    // already know.
    await page.getByRole("button", { name: "Command palette" }).click();
    const paletteInput = page.getByPlaceholder("Type a command");
    await expect(paletteInput).toBeVisible();

    await paletteInput.fill("kanban");
    const entry = page.getByRole("option", {
      name: KANBAN_COMMAND,
      exact: true,
    });
    await expect(entry).toBeVisible();
    await shot("2-palette-entry");

    await entry.click();
    await expect(paletteInput).toBeHidden();

    // The surface a person arrives at: the kanban tab, then the page's own
    // heading — mounted, not merely routed.
    const surface = page.locator('[data-feature-surface="kanban"]');
    await expect(surface).toBeVisible();
    await expect(
      surface.getByRole("heading", { name: "Kanban", level: 1 }),
    ).toBeVisible({ timeout: 60_000 });

    // Whichever end state the live work graph produces, the board resolved one
    // of them — a spinner that never settles is the failure this catches.
    await expect(
      surface
        .getByTestId("kanban-board")
        .or(surface.getByTestId("kanban-empty")),
    ).toBeVisible({ timeout: 60_000 });

    await shot("3-kanban-open");

    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
