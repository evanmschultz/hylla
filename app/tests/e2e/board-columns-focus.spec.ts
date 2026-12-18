import { transitionsDone } from "./a11y-ipc";
import { pressTab } from "./focus-tab";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";

/**
 * THE COLUMNS LIST GIVES FOCUS BACK WITH A RING THE PERSON CAN SEE (WCAG
 * 2.4.3, 2.4.7), against the live devserver. A browser draws no ring on a
 * focus set by script after a mouse open, so a person on the keyboard sees
 * one only because the list asks for it. Each engine is judged by real keys.
 */

function desktopOnly(info: TestInfo): void {
  test.skip(!/1280x800/.test(info.project.name), "judged at the desktop size");
}

/** Tab from the page's start to the header's Columns button. */
async function tabToColumns(page: Page): Promise<void> {
  const button = page.getByTestId("kanban-columns-open");
  await expect(button).toBeVisible({ timeout: 30_000 });
  let reached = false;
  for (let i = 0; i < 40 && !reached; i++) {
    await pressTab(page);
    reached = await button.evaluate((el) => el === document.activeElement);
  }
  expect(reached, "Tab reaches the Columns button").toBe(true);
}

/**
 * Whether `:focus-visible` holds and a ring is drawn: an outline, or a
 * shadow that spreads past the button. Tailwind leaves a zero-width shadow on
 * every button, so "any shadow" would pass with no ring at all.
 */
function ringOf(page: Page) {
  return page.getByTestId("kanban-columns-open").evaluate((el) => {
    const s = getComputedStyle(el);
    const spreads = [...s.boxShadow.matchAll(/(-?[\d.]+)px/g)]
      .map((m) => Number(m[1]))
      .filter((_, i) => i % 4 === 3);
    return {
      focused: el === document.activeElement,
      visible: el.matches(":focus-visible"),
      drawn:
        (s.outlineStyle !== "none" && Number.parseFloat(s.outlineWidth) > 0) ||
        spreads.some((n) => n > 0),
    };
  });
}

test.describe("the Columns list gives focus back (live devserver)", () => {
  for (const [how, close] of [
    ["Escape", (p: Page) => p.keyboard.press("Escape")],
    [
      "Enter on Close",
      async (p: Page) => {
        await p
          .getByRole("dialog", { name: "Columns" })
          .getByRole("button", { name: "Close" })
          .focus();
        await p.keyboard.press("Enter");
      },
    ],
  ] as const) {
    test(`opened by Enter and closed by ${how}, the Columns button has a visible ring`, async ({
      page,
    }, info) => {
      desktopOnly(info);
      await page.goto("/kanban.html");
      await tabToColumns(page);
      await page.keyboard.press("Enter");
      const dialog = page.getByRole("dialog", { name: "Columns" });
      await expect(dialog).toBeVisible();
      await close(page);
      await expect(dialog).toBeHidden();
      await transitionsDone(page);
      expect(await ringOf(page)).toEqual({
        focused: true,
        visible: true,
        drawn: true,
      });
      await page.screenshot({
        path: info.outputPath(
          `columns-ring-${how.replace(/\W+/g, "-")}-${info.project.name}.png`,
        ),
      });
    });
  }
});
