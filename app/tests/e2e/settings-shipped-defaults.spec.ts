import { expect, test } from "@playwright/test";
import { collectConsoleErrors } from "./console-collectors";
import {
  installTauriShellBridge,
  SHIPPED_DEFAULTS_ROUTES,
} from "./tauri-shell-bridge";

/**
 * A settings row the user edited no longer matches what this release ships:
 * the Settings window says so in one line, shows only what differs on request,
 * and puts the default back after one confirm — against the live devserver's
 * settings.db, through the same IPC commands the desktop issues.
 *
 * DESKTOP PROJECT ONLY: the edit is to one shared shipped row, and three
 * viewports editing and resetting it at once would decide each other's
 * assertions by scheduling. The settings window is a desktop surface; the
 * phone reaches the same component inside its sheet.
 *
 * The edited row is the shipped `omp` harness profile, which no other spec
 * reads by value; the test's own reset restores it, and `afterEach` resets it
 * again through the backend so a failed run leaves nothing behind.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const ROW = "harness_profiles/omp";

async function resetThroughBackend(): Promise<void> {
  const res = await fetch(`http://${BACKEND}/shipped_reset`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ id: ROW }),
  });
  expect(res.status, await res.text()).toBe(204);
}

test.describe("settings: kept edits against new defaults", () => {
  test.skip(
    ({ viewport }) => (viewport?.width ?? 0) < 1280,
    "one shared shipped row; the desktop project owns it",
  );

  test.afterEach(resetThroughBackend);

  test("names the edit, shows both sides, and takes the default after a confirm", async ({
    page,
  }, testInfo) => {
    const listed = await fetch(`http://${BACKEND}/harness`);
    const profiles = (await listed.json()) as Array<Record<string, unknown>>;
    const omp = profiles.find((p) => p.name === "omp");
    expect(omp, "the shipped omp profile is seeded").toBeTruthy();
    const edited = { ...omp, timeout_ms: Number(omp?.timeout_ms) + 1 };
    const saved = await fetch(`http://${BACKEND}/harness`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(edited),
    });
    expect(saved.status, await saved.text()).toBe(204);

    const errors = collectConsoleErrors(page);
    await installTauriShellBridge(page, BACKEND, SHIPPED_DEFAULTS_ROUTES);
    // About issues no command of its own, so the notice is the only backend read on the page.
    await page.goto("/settings.html?tab=about", { waitUntil: "load" });

    // Other specs share this backend, so the count is not ours to assert; the row is.
    const notice = page.getByRole("region", {
      name: "Settings that differ from the new defaults",
    });
    await expect(notice).toContainText(/differs? from the new defaults/);
    const shot = async (name: string) => {
      const file = testInfo.outputPath(`${name}.png`);
      await page.screenshot({ path: file });
      await testInfo.attach(name, { path: file, contentType: "image/png" });
    };
    await shot("shipped-defaults-notice");

    const review = notice.getByRole("button", {
      name: /^(Show|Hide) \d+ settings? differs? from the new defaults$/,
    });
    await review.focus();
    await page.keyboard.press("Enter");
    await expect(review).toHaveAttribute("aria-expanded", "true");
    const row = notice.getByRole("listitem").filter({ hasText: "omp" });
    await expect(row).toContainText("Harness");
    await expect(row.getByText("timeout_ms")).toBeVisible();
    await expect(row.getByText("Your edit", { exact: true })).toBeVisible();
    await expect(row.getByText("New default", { exact: true })).toBeVisible();
    await shot("shipped-defaults-review");

    await row.getByRole("button", { name: "Use new default" }).click();
    await expect(row.getByText("Replace your edit?")).toBeVisible();
    await shot("shipped-defaults-confirm");
    await row.getByRole("button", { name: "Replace" }).click();
    await expect(
      page.getByRole("listitem").filter({ hasText: "omp" }),
    ).toHaveCount(0);

    const after = await fetch(`http://${BACKEND}/shipped_differences`);
    const rows = (await after.json()) as Array<{ id: string }>;
    expect(rows.map((r) => r.id)).not.toContain(ROW);
    expect(errors).toEqual([]);
  });
});
