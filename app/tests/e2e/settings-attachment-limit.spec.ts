import type { Page } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import {
  type IpcPage,
  installSettingsIpc,
  reads,
  SETTINGS_WINDOW,
} from "./tauri-ipc-mock";
import { noticesUndeclared } from "./tauri-shell-bridge";

/**
 * Settings > Board > "Largest attachment" against the LIVE
 * devserver: the row shows the limit settings.db declares, and a size picked
 * there is the row the attach path reads.
 *
 * The settings window is a Tauri webview, so the IPC mock bridges the two
 * commands this row calls to the devserver's routes, failing the way each
 * command fails.
 *
 * ISOLATION: settings.db is shared across parallel specs and this row has one
 * value, so the test puts the shipped limit back when it ends.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const MB = 1024 * 1024;

async function installTauriMock(page: Page): Promise<void> {
  await installSettingsIpc(page, {
    origin: `http://${BACKEND}`,
    answers: {
      ...SETTINGS_WINDOW,
      // The Board tab's delivery row (settings and declared columns only) and
      // this row read these on mount.
      ...reads(
        "hylla_board_delivery_settings_get",
        "hylla_board_columns",
        "hylla_attachment_limits_get",
      ),
      // The Board tab's sessions and search rows read these; `null` is the
      // desktop's answer when nothing is declared, and no assertion here reads
      // those rows.
      hylla_board_sessions_get: { value: null },
      hylla_board_search_settings_get: { value: null },
      // The desktop answers a list here; null suffices: no assertion here
      // reads the model rows.
      hylla_model_settings_list: { value: null },
      // The settings store loads on mount.
      hylla_app_store_entries: { value: [] },
      pty_list_shells: { value: [] },
      wsl_list_distros: { value: [] },
      // General's Notices row reads this, if General is opened.
      hylla_notices_get: { value: noticesUndeclared() },
      // The bell reads the notices the desktop keeps; none kept here.
      hylla_bell_list: { value: [] },
    },
  });
  await page.addInitScript((base: string) => {
    (window as unknown as IpcPage).__e2eIpc.handle({
      hylla_attachment_limits_set: async (payload) => {
        const res = await fetch(`${base}/attachment_limits_set`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(payload?.limits),
        });
        if (!res.ok) throw `${res.status} ${await res.text()}`;
        return res.json();
      },
    });
  }, `http://${BACKEND}`);
}

async function declared(page: Page): Promise<unknown> {
  const res = await page.request.get(`http://${BACKEND}/attachment_limits`);
  expect(res.ok(), await res.text()).toBe(true);
  return ((await res.json()) as { limits: unknown }).limits;
}

/** The one project that changes the shared value; the others only read it. */
const WRITER = "desktop-1280x800";

test.describe("Settings > Largest attachment (live devserver, 3 viewports)", () => {
  test("shows the declared limit, readable and reachable", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    await installTauriMock(page);
    await page.goto("/settings.html?tab=board");
    const row = page.getByTestId("attachment-limit");
    await expect(row).toBeVisible({ timeout: 30_000 });
    const select = row.getByRole("combobox", { name: "Largest attachment" });
    // The writer project may hold another size for a moment.
    await expect(select).toHaveText(/^\d+ MB$/);
    await expect(select).toBeEnabled();
    await expect(row.locator('[role="alert"]')).toHaveCount(0);
    await row.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(
        `attachment-limit-${testInfo.project.name}.png`,
      ),
      animations: "disabled",
    });

    const axe = await new AxeBuilder({ page })
      .include('[data-testid="attachment-limit"]')
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 1)).toEqual([]);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("stores the size picked by keyboard", async ({ page }, testInfo) => {
    test.skip(
      testInfo.project.name !== WRITER,
      "settings.db is shared; one project writes",
    );
    const consoleErrors = collectBrowserErrors(page);
    const before = await declared(page);
    expect(before).toEqual({ max_bytes: 25 * MB });
    try {
      await installTauriMock(page);
      await page.goto("/settings.html?tab=board");
      const row = page.getByTestId("attachment-limit");
      await expect(row).toBeVisible({ timeout: 30_000 });
      const select = row.getByRole("combobox", { name: "Largest attachment" });
      await expect(select).toHaveText("25 MB");
      await select.focus();
      await page.keyboard.press("Enter");
      const option = page.getByRole("option", { name: "5 MB", exact: true });
      await expect(option).toBeVisible();
      await page.screenshot({
        path: testInfo.outputPath(
          `attachment-limit-open-${testInfo.project.name}.png`,
        ),
      });
      await page.keyboard.press("ArrowUp");
      await expect(option).toBeFocused();
      await page.keyboard.press("Enter");
      await expect(select).toHaveText("5 MB");
      await expect.poll(() => declared(page)).toEqual({ max_bytes: 5 * MB });
      expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    } finally {
      const restored = await page.request.post(
        `http://${BACKEND}/attachment_limits_set`,
        { data: before },
      );
      expect(restored.ok(), await restored.text()).toBe(true);
    }
  });
});
