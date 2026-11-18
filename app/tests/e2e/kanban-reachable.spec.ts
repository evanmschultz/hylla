import type { Page, TestInfo } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { openCommandPalette } from "./palette";
import { expect, test } from "./strict-page";
import {
  installTauriShellBridge,
  KANBAN_ROUTES,
  windowRequests,
} from "./tauri-shell-bridge";

/**
 * `kanban.spec.ts` navigates straight to `kanban.html`, which proves the board
 * renders and proves nothing about a person being able to FIND it. This one
 * starts on the first screen and never navigates anywhere: the board must
 * appear inside the app the person is already in, on the app's own background,
 * with no second window asked for. The sidebar route is `hylla-views.spec.ts`.
 */

const FIRST_SCREEN = "/";

/** The palette entry under test. */
const KANBAN_COMMAND = "Open the board";

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

const SURFACE = '[data-feature-surface="kanban"]';

/** Writes to disk by PATH: a passing test drops body attachments under `list`. */
async function shot(page: Page, testInfo: TestInfo, name: string) {
  const file = testInfo.outputPath(`${name}.png`);
  await page.screenshot({ path: file });
  await testInfo.attach(name, { path: file, contentType: "image/png" });
}

/**
 * The first opaque background at or above `selector`, and the page's own.
 * Equal means the surface is painted by the app, not by a page of its own.
 */
async function backgrounds(page: Page, selector: string) {
  return page.evaluate((sel) => {
    const opaque = (el: Element | null): string => {
      for (let at = el; at; at = at.parentElement) {
        const bg = getComputedStyle(at).backgroundColor;
        if (bg !== "rgba(0, 0, 0, 0)" && bg !== "transparent") return bg;
      }
      return "none";
    };
    return {
      surface: opaque(document.querySelector(sel)),
      app: getComputedStyle(document.body).backgroundColor,
    };
  }, selector);
}

/** The board resolved to a real end state inside the app, and asked for no window. */
async function expectBoardInApp(page: Page, testInfo: TestInfo) {
  const surface = page.locator(SURFACE);
  await expect(surface).toBeVisible();
  await expect(surface).toHaveAccessibleName("Board");
  await expect(
    surface.getByRole("heading", { name: "Board", level: 1 }),
  ).toBeVisible({ timeout: 60_000 });
  // Whichever end state the live work graph produces, the board resolved one
  // of them — a spinner that never settles is the failure this catches.
  await expect(
    surface.getByTestId("kanban-board").or(surface.getByTestId("kanban-empty")),
  ).toBeVisible({ timeout: 60_000 });

  // A screen reader lands in the board, not wherever the click was.
  await expect(surface).toBeFocused();

  const bg = await backgrounds(page, SURFACE);
  expect(bg.surface).toBe(bg.app);
  // One app: exactly one main landmark, the shell's.
  await expect(page.getByRole("main")).toHaveCount(1);

  expect(await windowRequests(page)).toEqual([]);
  await shot(page, testInfo, `board-in-app-${testInfo.project.name}`);
  await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(
    0,
  );
}

test.describe("the kanban opens inside the app", () => {
  test("from the command palette", async ({ page }, testInfo) => {
    // At 375 px the board's heading is in the page but not visible after the
    // palette opens the board. Card
    // edge-board-title-hidden-after-command-palette-at-375-2026-11-14.
    test.fixme(
      testInfo.project.name === "mobile-375x667",
      "turn back on and fix once the feature is built; card edge-board-title-hidden-after-command-palette-at-375-2026-11-14",
    );
    test.setTimeout(120_000);
    await installTauriShellBridge(page, BACKEND, KANBAN_ROUTES);
    const consoleErrors = collectBrowserErrors(page);

    await page.goto(FIRST_SCREEN);
    await expect(page.locator("#root")).not.toBeEmpty();
    await expect(page.locator(SURFACE)).toHaveCount(0);

    await openCommandPalette(page);
    const paletteInput = page.getByPlaceholder("Type a command");
    await expect(paletteInput).toBeVisible();
    await paletteInput.fill("kanban");
    const entry = page.getByRole("option", {
      name: KANBAN_COMMAND,
      exact: true,
    });
    await expect(entry).toBeVisible();
    await entry.click();
    await expect(paletteInput).toBeHidden();

    await expectBoardInApp(page, testInfo);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
