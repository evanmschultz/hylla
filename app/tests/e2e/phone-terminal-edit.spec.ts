import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";

/**
 * A LONG-PRESS ON THE PHONE TERMINAL OPENS ITS EDIT MENU, WITH PASTE, in a
 * real engine: the menu shows at the finger and wholly on screen wherever the
 * finger lands, it is clean under axe with finger-sized targets, a short tap
 * opens nothing, and Paste reads the clipboard and hands the text to the
 * terminal's paste path.
 *
 * The bar and gestures are the app's own, mounted for a terminal with no
 * shell behind it (`mount/terminalEdit.tsx`); nothing answers in place of the
 * desktop. So a paste that reached the terminal is read back from what the
 * page SAYS: the shell is not running. Bytes reaching a live shell, bracketed
 * where the program asked, are proven in `TerminalKeyBar.test.tsx` and on the
 * paired simulator, where iOS's own Paste confirmation is seen.
 *
 * The page's clipboard is a private one the spec fills; the machine's is
 * never read or written.
 */

const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

function phoneOnly(info: TestInfo): void {
  test.skip(
    !info.project.name.endsWith("375x667"),
    "a phone-sized page only; each engine at that size runs it",
  );
}

async function mount(page: Page): Promise<void> {
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountTerminalEdit } from "/tests/e2e/mount/terminalEdit.tsx"; mountTerminalEdit();',
  });
  await expect(page.getByRole("button", { name: "Keys" })).toBeVisible({
    timeout: 30_000,
  });
  await page.evaluate(() => document.fonts.ready);
}

/** A finger held still at (x, y) for `ms`, then lifted, as touch events. */
async function press(page: Page, x: number, y: number, ms: number) {
  const send = (type: string) =>
    page.getByTestId("terminal-surface").evaluate(
      (el, [kind, at]) => {
        const point = { clientX: at.x, clientY: at.y };
        const e = new Event(kind, { bubbles: true, cancelable: true });
        const touches = kind === "touchend" ? [] : [point];
        Object.defineProperty(e, "touches", { value: touches });
        Object.defineProperty(e, "changedTouches", { value: [point] });
        (document.elementFromPoint(at.x, at.y) ?? el).dispatchEvent(e);
      },
      [type, { x, y }] as const,
    );
  await send("touchstart");
  await page.waitForTimeout(ms);
  await send("touchend");
}

/** Whether the element lies wholly inside the viewport. */
async function onScreen(page: Page, testId: string): Promise<boolean> {
  const box = await page.getByTestId(testId).boundingBox();
  const view = page.viewportSize();
  if (box === null || view === null) return false;
  return (
    box.x >= 0 &&
    box.y >= 0 &&
    box.x + box.width <= view.width &&
    box.y + box.height <= view.height
  );
}

test.describe("long-press on the phone terminal", () => {
  test.describe.configure({ timeout: 90_000 });

  test("opens the edit menu with Paste, on screen, clean under axe", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    const menu = page.getByRole("toolbar", { name: "Edit" });

    // A tap is not a long-press.
    await press(page, 180, 200, 150);
    await expect(menu).toHaveCount(0);

    await press(page, 180, 200, 700);
    await expect(menu).toBeVisible();
    await expect(menu.getByRole("button")).toHaveText(["Paste"]);
    expect(await onScreen(page, "terminal-edit-menu")).toBe(true);

    const scan = await new AxeBuilder({ page })
      .include('[data-testid="terminal-edit-menu"]')
      .withTags(WCAG_TAGS)
      .withRules(["target-size"])
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
    await page.screenshot({
      path: info.outputPath(`terminal-edit-menu-${info.project.name}.png`),
    });

    // Pressed at the screen's edges, the whole menu stays on screen.
    const view = page.viewportSize();
    for (const [x, y] of [
      [4, 120],
      [(view?.width ?? 0) - 4, 120],
      [180, 4],
    ]) {
      await press(page, x, y, 700);
      await expect(menu).toBeVisible();
      expect(await onScreen(page, "terminal-edit-menu"), `${x},${y}`).toBe(
        true,
      );
    }
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("Paste reads the clipboard and gives it to the terminal", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    await page.evaluate(() => {
      window.__clipboardText = "echo from the clipboard";
    });

    await press(page, 180, 200, 700);
    const menu = page.getByRole("toolbar", { name: "Edit" });
    await menu.getByRole("button", { name: "Paste" }).click();
    await expect(menu).toHaveCount(0);

    // No shell behind this terminal: the text reached it and was refused,
    // and the page says why rather than dropping it unseen.
    const alert = page.getByTestId("terminal-clipboard-alert");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toContainText("this terminal's shell is not running");
    await page.screenshot({
      path: info.outputPath(`terminal-edit-pasted-${info.project.name}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
