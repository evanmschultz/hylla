import { BACKEND } from "./a11y-ipc";
import { AxeBuilder } from "./a11y-scan";
import { pressTab } from "./focus-tab";
import { expect, test } from "./strict-page";
import { installTauriShellBridge } from "./tauri-shell-bridge";

/**
 * "Run on restart" on a terminal tab, in the main window: a command the
 * dialog refuses marks its field, and the keyboard landing on that field
 * still shows where it is, in both themes.
 */
test("a refused launch command shows its focus ring, unlike its resting look", async ({
  page,
}, testInfo) => {
  test.skip(
    testInfo.project.name !== "desktop-1280x800",
    "the tab bar's menu is the desktop's; one viewport draws it",
  );
  await installTauriShellBridge(page, BACKEND, {});
  await page.goto("/", { waitUntil: "load" });
  const tab = page.locator('[data-tab-kind="terminal"]').first();
  await expect(tab).toBeVisible({ timeout: 30_000 });
  await tab.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Run on restart…" }).click();
  const dialog = page.getByRole("dialog", { name: "Run on restart" });
  const field = dialog.getByLabel("Command", { exact: true });
  await expect(field).toBeFocused();
  // A control character is refused out loud.
  await field.fill("echo\u0007hi");
  await field.press("Enter");
  await expect(dialog.getByRole("alert")).toBeVisible();
  await expect(field).toHaveAttribute("aria-invalid", "true");
  const ring = () =>
    field.evaluate((el) => {
      for (const a of el.getAnimations()) a.finish();
      return getComputedStyle(el).boxShadow;
    });
  await pressTab(page);
  await expect(field).not.toBeFocused();
  const resting = await ring();
  await pressTab(page, true);
  await expect(field).toBeFocused();
  expect(await ring()).not.toBe(resting);
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    await dialog.screenshot({
      path: testInfo.outputPath(`launch-command-refused-focused-${scheme}.png`),
      animations: "disabled",
    });
  }
  const scan = await new AxeBuilder({ page })
    .include('[role="dialog"]')
    .analyze();
  expect(scan.violations, JSON.stringify(scan.violations, null, 1)).toEqual([]);
});
