import type { Locator, Page, TestInfo } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import {
  installTauriShellBridge,
  SHIPPED_DEFAULTS_ROUTES,
} from "./tauri-shell-bridge";

/**
 * SETTINGS SEARCH: one box at the top of Settings finds any setting by its
 * title, its description or other words for it, opens its tab, marks the row
 * and puts the keyboard on its control — in the settings window and in the
 * phone's settings sheet, in Chromium and WebKit, at a phone's width too.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

/** The window page, or the phone's sheet mounted over it. */
type Host = "window" | "sheet";

function covered(info: TestInfo): void {
  test.skip(
    ![
      "desktop-1280x800",
      "mobile-375x667",
      "webkit-375x667",
      "webkit-1280x800",
    ].includes(info.project.name),
    "one wide and one phone-wide project per engine",
  );
}

async function open(page: Page, host: Host): Promise<Locator> {
  await installTauriShellBridge(page, BACKEND, SHIPPED_DEFAULTS_ROUTES, {
    store: "settings",
    entries: [["fontSettingsVersion", 1]],
  });
  await page.goto("/settings.html?tab=general", { waitUntil: "load" });
  if (host === "sheet") {
    await page.addScriptTag({
      type: "module",
      content: [
        'import "/src/mobile/phoneInputs.css";',
        'import { mountSettingsSheet } from "/tests/e2e/mount/settingsSheet.tsx";',
        'mountSettingsSheet("general");',
      ].join("\n"),
    });
  }
  const root =
    host === "sheet"
      ? page.getByTestId("phone-settings")
      : page.locator("body");
  const box = root.getByRole("searchbox", { name: "Search settings" });
  await expect(box).toBeVisible({ timeout: 30_000 });
  return root;
}

/** What the search last said, as a screen reader hears it. */
const said = (root: Locator) =>
  root.getByRole("status", { name: "Search result" });

/** The marked row, and whether focus is inside it. */
async function hit(page: Page) {
  return page.evaluate(() => {
    const marked = [...document.querySelectorAll("[data-setting-found]")];
    const el = marked[0] as HTMLElement | undefined;
    return {
      count: marked.length,
      title: el?.dataset.settingTitle ?? null,
      focused: el?.contains(document.activeElement) ?? false,
      outline: el ? getComputedStyle(el).outlineStyle : null,
      visible: el
        ? (() => {
            const r = el.getBoundingClientRect();
            return r.bottom > 0 && r.top < window.innerHeight;
          })()
        : false,
    };
  });
}

/** No sideways scroll anywhere on the page: a phone cannot pan to it. */
async function overflowX(page: Page): Promise<number> {
  return page.evaluate(() => {
    const doc = document.documentElement;
    return doc.scrollWidth - doc.clientWidth;
  });
}

for (const host of ["window", "sheet"] as const) {
  test.describe(`settings search in the ${host}`, () => {
    test.describe.configure({ timeout: 90_000 });

    test("finds a setting on another tab and takes the keyboard to it", async ({
      page,
    }, info) => {
      covered(info);
      const errors = collectBrowserErrors(page);
      const root = await open(page, host);
      const box = root.getByRole("searchbox", { name: "Search settings" });

      await box.fill("vim");
      const result = root.getByRole("button", { name: /Vim mode/ });
      await expect(result).toBeVisible();
      await page.screenshot({ path: info.outputPath(`${host}-results.png`) });
      await result.click();
      const editor = root.getByRole("tab", { name: /Editor/ });
      await expect(editor).toHaveAttribute("aria-selected", "true");
      await expect.poll(async () => (await hit(page)).title).toBe("Vim mode");
      const found = await hit(page);
      expect(found).toMatchObject({
        count: 1,
        focused: true,
        outline: "solid",
        visible: true,
      });
      await expect(said(root)).toHaveText("Vim mode, in Editor.");
      await page.screenshot({ path: info.outputPath(`${host}-vim.png`) });
      expect(await overflowX(page)).toBeLessThanOrEqual(0);
      expect(errors).toEqual([]);
    });

    test("finds by other words for it, from the keyboard alone", async ({
      page,
    }, info) => {
      covered(info);
      const root = await open(page, host);
      const box = root.getByRole("searchbox", { name: "Search settings" });
      await box.focus();
      await page.keyboard.type("thick code");
      await page.keyboard.press("Enter");
      await expect
        .poll(async () => (await hit(page)).title)
        .toBe("Font weight");
      expect((await hit(page)).focused).toBe(true);
      await page.screenshot({ path: info.outputPath(`${host}-weight.png`) });
    });

    test("a row behind a switch opens at the switch and says why", async ({
      page,
    }, info) => {
      covered(info);
      const root = await open(page, host);
      await root
        .getByRole("searchbox", { name: "Search settings" })
        .fill("letter spacing");
      const spacing = /Terminal letter spacing/;
      await root.getByRole("button", { name: spacing }).click();
      await expect
        .poll(async () => (await hit(page)).title)
        .toBe("Own font for the terminal");
      await expect(said(root)).toHaveText(
        "Terminal letter spacing shows when Own font for the terminal is on.",
      );
    });

    // A tab chosen after scrolling down another opens at its top: its title
    // never sits hidden under the tab bar.
    test("a tab chosen after scrolling another opens at its top", async ({
      page,
    }, info) => {
      covered(info);
      const root = await open(page, host);
      const main = root.locator("main");
      await main.evaluate((m) => {
        m.scrollTop = m.scrollHeight;
      });
      await expect
        .poll(() => main.evaluate((m) => m.scrollTop))
        .toBeGreaterThan(100);
      const terminal = root.getByRole("tab", { name: /Terminal/ });
      await terminal.click();
      await expect(terminal).toHaveAttribute("aria-selected", "true");
      const title = root.getByRole("tabpanel").locator("h1").first();
      await expect(title).toBeVisible();
      await page.screenshot({ path: info.outputPath(`${host}-tab-top.png`) });
      const [box, area, top] = await Promise.all([
        title.boundingBox(),
        main.boundingBox(),
        main.evaluate((m) => m.scrollTop),
      ]);
      expect(top).toBe(0);
      expect(box?.y ?? -1).toBeGreaterThanOrEqual(area?.y ?? 0);
    });

    test("says when nothing matches, and passes axe", async ({
      page,
    }, info) => {
      covered(info);
      const root = await open(page, host);
      const box = root.getByRole("searchbox", { name: "Search settings" });
      await box.fill("font");
      const { violations } = await new AxeBuilder({ page })
        .include("search")
        .withTags(WCAG_TAGS)
        .analyze();
      expect(violations.map((v) => `${v.id}: ${v.nodes.length}`)).toEqual([]);
      await box.fill("zebra");
      await expect(said(root)).toHaveText("No setting matches “zebra”.");
      await page.screenshot({ path: info.outputPath(`${host}-none.png`) });
    });
  });
}
