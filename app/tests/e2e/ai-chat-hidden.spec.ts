import type { Locator, Page } from "@playwright/test";
import { collectConsoleErrors } from "./console-collectors";
import { openCommandPalette, paletteMenu } from "./palette";
import { expect, test } from "./strict-page";
import {
  installTauriShellBridge,
  SHIPPED_DEFAULTS_ROUTES,
  windowRequests,
} from "./tauri-shell-bridge";

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** Any entry naming the chat: its old labels all said AI or assistant. */
const AI_ENTRY = /\bAI\b|assistant/i;

/**
 * The first line of every entry in an open menu and in each submenu it holds,
 * each submenu opened in turn, so an entry one level down is read too.
 */
async function menuEntries(page: Page, menu: Locator): Promise<string[]> {
  const label = (texts: string[]) =>
    texts.map((t) => t.split("\n")[0]?.trim() ?? "");
  const entries = label(await menu.getByRole("menuitem").allInnerTexts());
  const subs = menu.locator('[role="menuitem"][aria-haspopup="menu"]');
  for (let i = 0; i < (await subs.count()); i++) {
    // By key, so focus enters the submenu and ArrowLeft closes it again.
    await subs.nth(i).focus();
    await page.keyboard.press("ArrowRight");
    const sub = page.getByRole("menu").nth(1);
    await expect(sub).toBeVisible();
    entries.push(...label(await sub.getByRole("menuitem").allInnerTexts()));
    await page.keyboard.press("ArrowLeft");
    await expect(sub).toHaveCount(0);
  }
  return entries;
}

/**
 * The in-app AI chat calls model APIs straight from keychain keys, outside the
 * harness agents, lagom and the audit log. No build ships it, so no path in
 * the main window may reach it: not a button, a key, a palette entry, or a
 * settings window opened to "connect a provider".
 */
test.describe("the in-app AI chat has no way in", () => {
  test("no button, key or palette entry reaches it", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    await installTauriShellBridge(page, BACKEND, {});
    await page.goto("/", { waitUntil: "load" });
    await expect(
      page.getByRole("heading", { name: "Hylla", level: 1 }),
    ).toBeVisible();

    await expect(
      page.getByRole("button", { name: /open ai agent/i }),
    ).toHaveCount(0);
    await expect(page.getByText(/open the ai assistant/i)).toHaveCount(0);

    // Each old shortcut: open the panel, the mini window, ask about a
    // selection. The app picks its Mod key from the OS it reports, which a
    // browser tab does not, so both spellings are pressed.
    for (const mod of ["Meta", "Control"]) {
      for (const key of ["i", "Shift+i", "j"]) {
        await page.keyboard.press(`${mod}+${key}`);
      }
    }
    await expect(
      page.locator('textarea[placeholder^="Ask Hylla anything"]'),
    ).toHaveCount(0);
    await expect(page.locator("[data-ai-mini-window]")).toHaveCount(0);
    // The chat's old fallback opened Settings on Models; nothing may open now.
    expect(await windowRequests(page)).toEqual([]);

    // Where the row has no room, More holds what left it: it and every menu
    // inside it are a way in too.
    const more = await paletteMenu(page);
    if (more !== null) {
      const entries = await menuEntries(page, more);
      // Control: More lists what left the row, so an absent AI entry means
      // something, and the submenu was read, not skipped.
      expect(entries).toContain("Command palette");
      expect(entries).toContain("Terminal");
      expect(entries.filter((e) => AI_ENTRY.test(e))).toEqual([]);
      await page.keyboard.press("Escape");
      await expect(page.getByRole("menu")).toHaveCount(0);
    }

    await openCommandPalette(page);
    const palette = page.getByRole("dialog");
    await expect(palette).toBeVisible();
    // Control: the palette lists commands, so an absent AI one means something.
    await expect(palette.getByText("Open settings")).toBeVisible();
    await page.keyboard.type("AI");
    await expect(palette.getByRole("combobox")).toHaveValue("AI");
    await expect(palette.getByText(/toggle ai agent/i)).toHaveCount(0);
    await expect(palette.getByText(/ask ai about selection/i)).toHaveCount(0);

    const file = testInfo.outputPath(`palette-ai-${testInfo.project.name}.png`);
    await page.screenshot({ path: file });
    await testInfo.attach("palette-ai", {
      path: file,
      contentType: "image/png",
    });
    await page.keyboard.press("Escape");

    expect(consoleErrors, consoleErrors.join("\n")).toEqual([]);
  });

  /**
   * A private terminal used to say "hidden from AI". With no chat, the pill
   * says what is true, and pressing it is how a pointer, a keyboard or a
   * screen reader asks for the detail.
   */
  test("a private terminal's pill says what is true and opens on a key", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name === "mobile-375x667",
      "the phone-width bar shows the private state as an icon, not the pill",
    );
    const consoleErrors = collectConsoleErrors(page);
    await installTauriShellBridge(page, BACKEND, {});
    await page.goto("/", { waitUntil: "load" });
    await expect(
      page.getByRole("heading", { name: "Hylla", level: 1 }),
    ).toBeVisible();

    await page.getByRole("button", { name: "Command palette" }).click();
    await page.keyboard.type("New private terminal");
    await page.getByRole("dialog").getByText("New private terminal").click();

    const pill = page.getByRole("button", { name: "Private: not saved" });
    await expect(pill).toBeVisible();
    await expect(page.locator("footer")).not.toContainText(/\bAI\b/);
    await expect(pill).toHaveAttribute("aria-expanded", "false");

    const detail = page.getByText(
      "This tab is not saved. It won't come back after a restart.",
    );
    // The new terminal takes focus once it is up; the pill is pressed after.
    await expect(
      page.getByRole("textbox", { name: "Terminal input" }),
    ).toBeFocused();
    await pill.click();
    await expect(pill).toHaveAttribute("aria-expanded", "true");
    await expect(detail).toBeVisible();
    // The shot is of the settled popover, not a frame of its fade-in.
    await page.evaluate(() =>
      Promise.all(document.getAnimations().map((a) => a.finished)),
    );
    const file = testInfo.outputPath(
      `private-pill-${testInfo.project.name}.png`,
    );
    await page.screenshot({ path: file });
    await testInfo.attach("private-pill", {
      path: file,
      contentType: "image/png",
    });

    // Escape closes it and hands focus back, so Enter reopens it from there.
    await page.keyboard.press("Escape");
    await expect(detail).toHaveCount(0);
    await expect(pill).toBeFocused();
    const focused = testInfo.outputPath(
      `private-pill-focused-${testInfo.project.name}.png`,
    );
    await page.screenshot({ path: focused });
    await testInfo.attach("private-pill-focused", {
      path: focused,
      contentType: "image/png",
    });
    await page.keyboard.press("Enter");
    await expect(pill).toHaveAttribute("aria-expanded", "true");
    await expect(detail).toBeVisible();
    await page.keyboard.press("Escape");

    expect(consoleErrors, consoleErrors.join("\n")).toEqual([]);
  });

  test("Settings lists no Agents tab and no chat shortcuts", async ({
    page,
  }, testInfo) => {
    await installTauriShellBridge(page, BACKEND, {
      hylla_shipped_differences: "GET /shipped_differences",
      hylla_shipped_reset: "POST /shipped_reset",
    });
    await page.goto("/settings.html?tab=shortcuts", { waitUntil: "load" });
    await expect(
      page.getByRole("heading", { name: "Shortcuts", exact: true }),
    ).toBeVisible({ timeout: 30_000 });

    await expect(page.getByRole("tab", { name: "Agents" })).toHaveCount(0);
    await expect(page.getByRole("tab", { name: "Models" })).toHaveCount(1);
    for (const label of [
      "Toggle AI agent",
      "Toggle AI chat window",
      "Ask AI about selection",
      "Trigger AI completion",
      "Toggle Shell / AI input",
    ]) {
      await expect(page.getByText(label, { exact: true })).toHaveCount(0);
    }
    await expect(
      page.getByRole("heading", { name: "AI", exact: true }),
    ).toHaveCount(0);
    // Control: coding agents in the terminal are not the chat and stay listed.
    await expect(
      page.getByText("Jump to agent needing attention", { exact: true }),
    ).toBeVisible();

    const file = testInfo.outputPath(
      `settings-shortcuts-${testInfo.project.name}.png`,
    );
    await page.screenshot({ path: file });
    await testInfo.attach("settings-shortcuts", {
      path: file,
      contentType: "image/png",
    });
  });

  test("an old link to the Agents tab lands on General", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    await installTauriShellBridge(page, BACKEND, SHIPPED_DEFAULTS_ROUTES);
    await page.goto("/settings.html?tab=agents", { waitUntil: "load" });

    await expect(
      page.getByRole("heading", { name: "General", exact: true }),
    ).toBeVisible({ timeout: 30_000 });
    await expect(page.getByRole("tab", { name: "Agents" })).toHaveCount(0);
    await expect(page.getByRole("tab", { name: "General" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    // Control: General drew its whole body, its last font row included, not a
    // crash.
    await expect(
      page.getByRole("combobox", { name: "Bold step" }),
    ).toBeVisible();

    const file = testInfo.outputPath(
      `settings-agents-link-${testInfo.project.name}.png`,
    );
    await page.screenshot({ path: file, fullPage: true });
    await testInfo.attach("settings-agents-link", {
      path: file,
      contentType: "image/png",
    });
    expect(consoleErrors, consoleErrors.join("\n")).toEqual([]);
  });
});
