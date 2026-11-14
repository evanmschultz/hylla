import type { Page } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import {
  type IpcPage,
  installSettingsIpc,
  SETTINGS_WINDOW,
} from "./tauri-ipc-mock";
import { noticesUndeclared } from "./tauri-shell-bridge";

/**
 * Settings > Trusted folders against the LIVE devserver: a decision stored in
 * settings.db is listed, and Remove takes it back to "no decision".
 *
 * The settings window is a Tauri webview, so the IPC mock bridges the two
 * commands this view calls to the real routes, failing the way each command
 * fails. The devserver's `/trust_list` is a bare row list with Unix seconds;
 * the bridge answers in the Tauri command's `{ items, truncated }` shape with
 * RFC 3339 times, because that is the leg the settings window runs on.
 *
 * ISOLATION: settings.db is shared across parallel specs, so each run seeds a
 * path of its own and every assertion is scoped to that path.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

async function installTauriMock(page: Page): Promise<void> {
  await installSettingsIpc(page, {
    origin: `http://${BACKEND}`,
    answers: {
      ...SETTINGS_WINDOW,
      hylla_notices_get: { value: noticesUndeclared() },
      // The value the Mac ships (crates/hylla-settings/seed/notice_read_sync.json).
      hylla_notice_read_sync_get: { value: { preference: { sync: true } } },
      // General, where Settings opens, lists these on mount.
      hylla_app_store_entries: { value: [] },
      pty_list_shells: { value: [] },
      wsl_list_distros: { value: [] },
      // General's login-launch row asks the autostart plugin, and its code
      // font row asks whether the terminal can draw that font. `null` suffices:
      // no assertion here reads either row.
      "plugin:autostart|is_enabled": { value: null },
      installed_font_family: { value: null },
    },
  });
  await page.addInitScript((base: string) => {
    (window as unknown as IpcPage).__e2eIpc.handle({
      hylla_trust_list: async () => {
        const res = await fetch(`${base}/trust_list`);
        if (!res.ok) throw `${res.status} ${await res.text()}`;
        const rows = (await res.json()) as {
          path: string;
          kind: string;
          decision: string;
          decided_at: number;
        }[];
        return {
          items: rows.map((r) => ({
            ...r,
            decided_at: new Date(r.decided_at * 1000)
              .toISOString()
              .replace(/\.\d{3}Z$/, "Z"),
          })),
          truncated: false,
        };
      },
      hylla_trust_revoke: async (payload) => {
        const res = await fetch(`${base}/trust_revoke`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ path: payload?.path }),
        });
        if (!res.ok) throw `${res.status} ${await res.text()}`;
        return res.json();
      },
      // The files below the folders: the route's own shape is the
      // command's, so both pass straight through.
      hylla_file_trust_list: async () => {
        const res = await fetch(`${base}/file_trust_list`);
        if (!res.ok) throw `${res.status} ${await res.text()}`;
        return res.json();
      },
      hylla_file_trust_revoke: async (payload) => {
        const res = await fetch(`${base}/file_trust_revoke`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ path: payload?.path }),
        });
        if (!res.ok) throw `${res.status} ${await res.text()}`;
        return res.json();
      },
    });
  }, `http://${BACKEND}`);
}

test.describe("Settings > Trusted folders (live devserver, 3 viewports)", () => {
  // The refusals and the popup name this tab, so Settings opened the normal
  // way (on General) must show it without scrolling the tab row.
  test("every tab is in view when Settings opens on General", async ({
    page,
  }, testInfo) => {
    await installTauriMock(page);
    await page.goto("/settings.html");
    const general = page.getByRole("tab", { name: "General" });
    await expect(general).toHaveAttribute("aria-selected", "true", {
      timeout: 30_000,
    });
    // Header and tabs must come from the same settled layout pass.
    const layout = await page.evaluate(async () => {
      await document.fonts.ready;
      const rect = (el: Element | null) => {
        const r = el?.getBoundingClientRect();
        return r ? { x: r.x, y: r.y, right: r.right, bottom: r.bottom } : null;
      };
      return {
        list: rect(document.querySelector('[role="tablist"]')),
        header: rect(document.querySelector("header")),
        width: window.innerWidth,
        tabs: [...document.querySelectorAll('[role="tab"]')].map((t) => ({
          name: t.textContent ?? "",
          box: rect(t),
        })),
      };
    });
    const { list, header, width } = layout;
    expect(list).not.toBeNull();
    expect(header).not.toBeNull();
    // No Agents tab: it holds only the hidden in-app chat's settings (DL-403
    // item 8).
    expect(layout.tabs.map((t) => t.name)).toEqual([
      "General",
      "Editor",
      "Terminal",
      "Sidebar",
      "Board",
      "Themes",
      "Shortcuts",
      "Models",
      "Harnesses",
      "Prompts",
      "Pairing",
      "Trusted folders",
      "About & licences",
    ]);
    for (const { name, box } of layout.tabs) {
      expect(box, `${name} has a box`).not.toBeNull();
      if (!box || !list || !header) continue;
      expect(box.x, `${name} left edge`).toBeGreaterThanOrEqual(list.x - 0.5);
      expect(box.right, `${name} right edge`).toBeLessThanOrEqual(
        Math.min(list.right, width) + 0.5,
      );
      // Inside the header, never painted over the section below it.
      expect(box.bottom, `${name} bottom edge`).toBeLessThanOrEqual(
        header.bottom + 0.5,
      );
    }
    await page.screenshot({
      path: `.playwright-mcp/settings-general-tabs-${testInfo.project.name}.png`,
    });
    await page.getByRole("tab", { name: "Trusted folders" }).click();
    await expect(page.getByTestId("trusted-folders")).toBeVisible();
  });

  test("lists a stored denial and Remove undoes it", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    const path = `/tmp/hylla-e2e-trust/${testInfo.project.name}-${Date.now()}-${Math.floor(Math.random() * 1e6)}`;
    const seeded = await page.request.post(`http://${BACKEND}/trust_set`, {
      data: { path, kind: "repo", decision: "denied" },
    });
    expect(seeded.ok(), await seeded.text()).toBe(true);

    await installTauriMock(page);
    await page.goto("/settings.html?tab=trust");
    const section = page.getByTestId("trusted-folders");
    await expect(section).toBeVisible({ timeout: 30_000 });
    await expect(
      page.getByRole("tab", { name: "Trusted folders" }),
    ).toHaveAttribute("aria-selected", "true");

    const row = section.locator(`[data-path="${path}"]`);
    await expect(row).toBeVisible();
    await expect(row).toContainText("Not trusted");
    await expect(section.locator('[role="alert"]')).toHaveCount(0);
    // The file decisions load from the live backend below the folders. Which
    // rows it holds is other specs' doing, so only its having loaded is
    // judged here: the list or the line that says there is none.
    const files = section.getByTestId("trusted-files");
    await expect(
      files.getByRole("heading", { name: "Files you were asked about" }),
    ).toBeVisible();
    await expect(
      files
        .getByTestId("trusted-files-list")
        .or(files.getByTestId("trusted-files-empty")),
    ).toBeVisible();
    await page.screenshot({
      path: `.playwright-mcp/trusted-folders-${testInfo.project.name}.png`,
      fullPage: true,
    });

    await row
      .getByRole("button", { name: `Remove decision for ${path}` })
      .click();
    await expect(row).toHaveCount(0);
    const check = await page.request.post(`http://${BACKEND}/trust_check`, {
      data: { path },
    });
    expect(await check.json()).toEqual({ decision: "unknown" });
    await page.screenshot({
      path: `.playwright-mcp/trusted-folders-removed-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
