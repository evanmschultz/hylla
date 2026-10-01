import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";

/**
 * THE TERMINAL'S KEYS SHEET in a real browser: it opens, a combination is
 * picked and read before it is sent, sending closes it, and the open sheet is
 * clean under axe with finger-sized targets — at 100% and 150%.
 *
 * The phone build's own page needs a paired desktop, so this mounts the same
 * sheet (`mount/terminalKeys.tsx`) on a page Vite serves and records what it
 * would write to the terminal. The button that opens it on the phone, and the
 * write itself, are held by `TerminalKeyBar.test.tsx`; how the sheet sits over
 * a live terminal is seen on the simulator.
 */

const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
/** An iPhone 17 Pro's screen, in points. */
const PHONE = { width: 402, height: 874 };

function oneProjectPerEngine(info: TestInfo): void {
  test.skip(
    !["desktop-1280x800", "webkit-1280x800"].includes(info.project.name),
    "each case sets its own viewport; one project per engine covers them",
  );
}

async function mount(page: Page, zoom: number): Promise<void> {
  // The phone lays its page out 1/zoom as wide and scales it up.
  await page.setViewportSize({
    width: Math.round(PHONE.width / zoom),
    height: Math.round(PHONE.height / zoom),
  });
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountTerminalKeys } from "/tests/e2e/mount/terminalKeys.tsx"; mountTerminalKeys();',
  });
  await expect(page.getByRole("button", { name: "Keys" })).toBeVisible({
    timeout: 30_000,
  });
  await page.evaluate(() => document.fonts.ready);
}

const sent = (page: Page) => page.evaluate(() => window.__terminalKeys);

for (const zoom of [1, 1.5]) {
  test.describe(`the terminal's keys sheet at ${zoom * 100}%`, () => {
    // WebKit alone spends most of the 30 s default mounting under a loaded
    // host; the steps themselves are short.
    test.describe.configure({ timeout: 90_000 });

    test("opens, sends Ctrl+C, closes, and passes axe while open", async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      const errors = collectBrowserErrors(page);
      await mount(page, zoom);

      await page.getByRole("button", { name: "Keys" }).click();
      const sheet = page.getByRole("dialog", { name: "Keys" });
      await expect(sheet).toBeVisible();
      // The sheet slides in; axe reads contrast off the settled paint.
      await expect
        .poll(() =>
          sheet.evaluate((el) =>
            el.getAnimations().every((a) => a.playState === "finished"),
          ),
        )
        .toBe(true);

      const scan = await new AxeBuilder({ page })
        .include("[data-terminal-keys-sheet]")
        .withTags(WCAG_TAGS)
        .withRules(["target-size"])
        .analyze();
      await info.attach(`axe-terminal-keys-${info.project.name}.json`, {
        body: JSON.stringify(scan.violations, null, 2),
        contentType: "application/json",
      });
      expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

      // Nothing leaves the screen: Close above and Send below stay reachable.
      const viewport = page.viewportSize();
      for (const name of ["Close", "Send"]) {
        const box = await sheet.getByRole("button", { name }).boundingBox();
        expect(box, name).not.toBeNull();
        expect(box?.y ?? -1, name).toBeGreaterThanOrEqual(0);
        expect((box?.y ?? 0) + (box?.height ?? 0), name).toBeLessThanOrEqual(
          viewport?.height ?? 0,
        );
      }

      const send = sheet.getByRole("button", { name: "Send", exact: true });
      await expect(send).toBeDisabled();
      await sheet.getByRole("button", { name: "Control" }).click();
      const c = sheet.getByRole("button", { name: "C", exact: true });
      await c.scrollIntoViewIfNeeded();
      await c.click();
      await expect(sheet.getByTestId("chord-preview")).toHaveText("Ctrl + C");
      // Picked, not sent: the combination is read first.
      expect(await sent(page)).toEqual([]);

      await page.screenshot({
        path: info.outputPath(`terminal-keys-${zoom}-${info.project.name}.png`),
      });

      await send.click();
      await expect(sheet).toBeHidden();
      expect(await sent(page)).toEqual([{ kind: "bytes", data: "\u0003" }]);

      // Close leaves without sending anything more.
      await page.getByRole("button", { name: "Keys" }).click();
      await expect(sheet).toBeVisible();
      await sheet.getByRole("button", { name: "Close" }).click();
      await expect(sheet).toBeHidden();
      expect(await sent(page)).toHaveLength(1);

      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  });
}
