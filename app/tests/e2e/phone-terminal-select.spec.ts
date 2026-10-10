import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";

/**
 * TEXT IN THE PHONE TERMINAL SELECTS AS TEXT DOES EVERYWHERE ON THE PHONE, in
 * a real engine: the grid's text lies over the grid cell for cell, so what
 * the system highlights is what the grid shows under it; the engine's own
 * selection gesture selects it; the terminal's selection follows; Copy gives
 * the words; and the selection stays on its words while output arrives and
 * while the reader scrolls.
 *
 * The long-press, its handles and the iOS Copy menu are the system's own and
 * no engine here makes them: the paired simulator shows those. Here the
 * selection is set on the page as the system sets one, and the engine fires
 * its own selection events.
 *
 * What a copy carries is read at the page's own copy event; the machine's
 * clipboard is never read or written.
 */

function phoneOnly(info: TestInfo): void {
  test.skip(
    !info.project.name.endsWith("375x667"),
    "a phone-sized page only; each engine at that size runs it",
  );
}

const LINES = [
  "$ claude",
  "select the WORD here",
  "界 wide then WORD too",
  ...Array.from({ length: 10 }, (_, i) => `line ${i}`),
];

async function mount(page: Page): Promise<void> {
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.evaluate(() => document.fonts.ready);
  await page.addScriptTag({
    type: "module",
    content: `import { mountTerminalSelect } from "/tests/e2e/mount/terminalSelect.tsx"; mountTerminalSelect(${JSON.stringify(LINES)});`,
  });
  await page.waitForFunction(() => window.__term !== undefined, null, {
    timeout: 30_000,
  });
  // Rows laid over the grid once it has drawn.
  await expect(
    page.locator(".hylla-term-text [data-term-row]").nth(1),
  ).toHaveText(LINES[1]);
}

type Box = { left: number; top: number; width: number; height: number };

/** Where the grid draws columns [from, from + count) of row `row`. */
function gridCells(page: Page, row: number, from: number, count: number) {
  return page.evaluate(
    ([row, from, count]) => {
      const term = window.__term;
      const core = (
        term as unknown as {
          _core: {
            _renderService: {
              dimensions: { css: { cell: { width: number; height: number } } };
            };
          };
        }
      )._core;
      const cell = core._renderService.dimensions.css.cell;
      const screen = term.element
        ?.querySelector(".xterm-screen")
        ?.getBoundingClientRect();
      if (!screen) throw new Error("no screen");
      return {
        left: screen.left + from * cell.width,
        top: screen.top + row * cell.height,
        width: count * cell.width,
        height: cell.height,
      };
    },
    [row, from, count] as const,
  );
}

/**
 * The box of `text` at its first place in row `row` of the laid-over text;
 * with `select`, the page's selection is left on it.
 */
function laidText(
  page: Page,
  row: number,
  text: string,
  select = false,
): Promise<Box> {
  return page.evaluate(
    ([row, text, select]) => {
      const el = document.querySelectorAll(".hylla-term-text [data-term-row]")[
        row
      ];
      const all = el?.textContent ?? "";
      const at = all.indexOf(text);
      if (!el || at < 0) throw new Error(`"${text}" not in row ${row}`);
      // Walk to the text node and offset holding character `at`.
      const point = (offset: number): [Node, number] => {
        const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
        let left = offset;
        for (let n = walk.nextNode(); n; n = walk.nextNode()) {
          const len = n.textContent?.length ?? 0;
          if (left <= len) return [n, left];
          left -= len;
        }
        throw new Error("offset past the row");
      };
      const range = document.createRange();
      range.setStart(...point(at));
      range.setEnd(...point(at + text.length));
      if (select) {
        const sel = document.getSelection();
        sel?.removeAllRanges();
        sel?.addRange(range);
      }
      const r = range.getBoundingClientRect();
      return { left: r.left, top: r.top, width: r.width, height: r.height };
    },
    [row, text, select] as const,
  );
}

/** The page's selection on `text` in row `row`, once the engine has said so. */
async function selectLaid(page: Page, row: number, text: string) {
  await laidText(page, row, text, true);
  await expect.poll(() => copied(page)).toBe(text);
}

function expectOver(text: Box, grid: Box): void {
  // Within a pixel: the system's highlight sits on the grid's own cells.
  // WebKit hands a range's box out to whole pixels, which moves an edge by up
  // to one. A run of text is as tall as its font, not its row, so rows are
  // matched by their middles.
  const said = JSON.stringify({ text, grid });
  expect(Math.abs(text.left - grid.left), said).toBeLessThanOrEqual(1);
  expect(Math.abs(text.width - grid.width), said).toBeLessThanOrEqual(1);
  expect(Math.abs(middle(text) - middle(grid)), said).toBeLessThanOrEqual(1);
}

function middle(box: { top: number; height: number }): number {
  return box.top + box.height / 2;
}

/** What the page's copy event puts on the clipboard, as Copy fires it. */
function copied(page: Page): Promise<string | null> {
  return page.evaluate(() => {
    let text: string | null = null;
    const data = new DataTransfer();
    const e = new ClipboardEvent("copy", {
      clipboardData: data,
      bubbles: true,
      cancelable: true,
    });
    document.dispatchEvent(e);
    if (e.defaultPrevented) text = data.getData("text/plain");
    return text;
  });
}

/**
 * What the page has selected, and whether the grid draws a selection of its
 * own: it must not, or two highlights would stand on the screen.
 */
const selected = (page: Page) =>
  page.evaluate(() => ({
    page: document.getSelection()?.toString() ?? "",
    grid: window.__term.hasSelection(),
  }));

test.describe("selecting text in the phone terminal", () => {
  test.describe.configure({ timeout: 90_000 });

  test("lies over the grid cell for cell, selects, copies, and stays put", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);

    // Each word over its cells, after a wide character too.
    expectOver(
      await laidText(page, 1, "WORD"),
      await gridCells(page, 1, 11, 4),
    );
    expectOver(
      await laidText(page, 2, "WORD"),
      await gridCells(page, 2, 13, 4),
    );

    // Selected on the page, Copy gives the word, and the system's highlight
    // is the only one.
    const word = await gridCells(page, 1, 11, 4);
    await selectLaid(page, 1, "WORD");
    expect(await selected(page)).toEqual({ page: "WORD", grid: false });
    expect(await copied(page)).toBe("WORD");
    await page.screenshot({
      path: info.outputPath(`terminal-selected-${info.project.name}.png`),
    });

    // Output arrives and scrolls the grid: the selection keeps its word, and
    // its box follows the word up.
    await page.evaluate(
      () =>
        new Promise<void>((done) =>
          window.__term.write(
            `\r\n${Array.from({ length: 12 }, (_, i) => `more ${i}`).join("\r\n")}`,
            done,
          ),
        ),
    );
    await page.waitForTimeout(100);
    expect((await selected(page)).page).toBe("WORD");
    expect(await copied(page)).toBe("WORD");
    const moved = await page.evaluate(() => {
      const r = document.getSelection()?.getRangeAt(0).getBoundingClientRect();
      return r ? { top: r.top, height: r.height } : null;
    });
    const viewportY = await page.evaluate(
      () => window.__term.buffer.active.viewportY,
    );
    expect(viewportY).toBeGreaterThan(0);
    if (moved === null) throw new Error("nothing selected after the output");
    expect(
      Math.abs(middle(moved) - (middle(word) - viewportY * word.height)),
    ).toBeLessThanOrEqual(1);

    // Scrolled back, the word is back where it was drawn, still selected.
    await page.evaluate(() => window.__term.scrollToTop());
    await page.waitForTimeout(100);
    expect((await selected(page)).page).toBe("WORD");
    expectOver(
      await page.evaluate(() => {
        const r = document
          .getSelection()
          ?.getRangeAt(0)
          .getBoundingClientRect();
        if (!r) throw new Error("nothing selected");
        return { left: r.left, top: r.top, width: r.width, height: r.height };
      }),
      word,
    );
    await page.screenshot({
      path: info.outputPath(`terminal-selected-after-${info.project.name}.png`),
    });

    // Let go, the selection goes and the text shows the grid again.
    await page.evaluate(() => document.getSelection()?.removeAllRanges());
    await expect.poll(() => selected(page)).toEqual({ page: "", grid: false });
    expect(await copied(page)).toBeNull();
    await expect(
      page.locator(".hylla-term-text [data-term-row]").first(),
    ).toHaveText(LINES[0]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a finger on a handle widens the selection; elsewhere it scrolls", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await mount(page);
    await selectLaid(page, 1, "WORD");

    const near = await page.evaluate(
      ([x, y]) => {
        const surface = document.querySelector(
          '[data-testid="terminal-surface"]',
        );
        const r = document
          .getSelection()
          ?.getRangeAt(0)
          .getBoundingClientRect();
        if (!surface || !r) throw new Error("no selection");
        const yields = (px: number, py: number) => {
          // The same question the phone's drag handler asks.
          const e = new Event("touchstart", {
            bubbles: true,
            cancelable: true,
          });
          Object.defineProperty(e, "touches", {
            value: [{ clientX: px, clientY: py }],
          });
          surface.dispatchEvent(e);
          const m = new Event("touchmove", { bubbles: true, cancelable: true });
          Object.defineProperty(m, "touches", {
            value: [{ clientX: px, clientY: py + 60 }],
          });
          surface.dispatchEvent(m);
          const end = new Event("touchend", {
            bubbles: true,
            cancelable: true,
          });
          Object.defineProperty(end, "touches", { value: [] });
          surface.dispatchEvent(end);
          return !m.defaultPrevented;
        };
        return {
          end: yields(r.right, r.bottom),
          start: yields(r.left, r.top),
          far: yields(x, y),
        };
      },
      [300, 500] as const,
    );
    // Near either end the drag is the handle's; far off it is a scroll.
    expect(near).toEqual({ end: true, start: true, far: false });
    expect((await selected(page)).page).toBe("WORD");
  });
});
