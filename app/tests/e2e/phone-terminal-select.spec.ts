import type { Page, TestInfo } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";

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
  // Precondition: the cell was measured on the face the page draws now, not
  // on a fallback shown while the font loaded. The text's spacing is sized
  // from that measure, so a stale one moves every word off its cells.
  const measure = await page.evaluate(() => {
    const term = window.__term;
    const said = (term as unknown as { _core: { _charSizeService: Box } })._core
      ._charSizeService.width;
    const span = document.createElement("span");
    span.style.cssText =
      "position:fixed;left:-99999px;top:0;visibility:hidden;white-space:pre;font-kerning:none;font-variant-ligatures:none;";
    span.style.fontFamily = term.options.fontFamily ?? "";
    span.style.fontSize = `${term.options.fontSize}px`;
    span.textContent = "W".repeat(32);
    document.body.append(span);
    const now = span.getBoundingClientRect().width / 32;
    span.remove();
    return { said, now };
  });
  expect(measure.said, JSON.stringify(measure)).toBe(measure.now);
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
 * Has the page's web clipboard keep what it is given, in `written`, in place
 * of the machine's clipboard: a hardware Cmd+C writes there inside the key.
 */
async function keepClipboardWrites(page: Page) {
  await page.evaluate(() => {
    const kept: string[] = [];
    (window as unknown as { __written: string[] }).__written = kept;
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (text: string) => {
          kept.push(text);
        },
      },
    });
  });
  return () =>
    page.evaluate(
      () => (window as unknown as { __written: string[] }).__written,
    );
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

/** The box of the page's selection; null when nothing is selected. */
const selectionBox = (page: Page) =>
  page.evaluate(() => {
    const sel = document.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) return null;
    const r = sel.getRangeAt(0).getBoundingClientRect();
    return { left: r.left, top: r.top, width: r.width, height: r.height };
  });

/** Writes `data` to the grid and waits for it to be drawn. */
async function write(page: Page, data: string): Promise<void> {
  await page.evaluate(
    (data) =>
      new Promise<void>((done) => {
        window.__term.write(data, () =>
          requestAnimationFrame(() => requestAnimationFrame(() => done())),
        );
      }),
    data,
  );
}

/** Output written every `ms` until stopped, as a busy program prints. */
function stream(page: Page, ms: number, linesPerTick: number) {
  return page.evaluate(
    ([ms, n]) => {
      let tick = 0;
      const id = setInterval(() => {
        for (let i = 0; i < n; i++) window.__term.write(`\r\ntick ${tick++}`);
      }, ms);
      (window as unknown as { __stop: () => void }).__stop = () =>
        clearInterval(id);
    },
    [ms, linesPerTick] as const,
  );
}

async function stopStream(page: Page): Promise<void> {
  await page.evaluate(() =>
    (window as unknown as { __stop: () => void }).__stop(),
  );
  await write(page, "");
}

test.describe("selecting text in the phone terminal", () => {
  test.describe.configure({ timeout: 90_000 });

  test("a word pressed while output streams is selected on lift, on its cells", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    // The grid full to its last row, the word to press on that row.
    const fill = Array.from({ length: 6 }, (_, i) => `fill ${i}`).join("\r\n");
    await write(page, `\r\n${fill}\r\npress HERE now`);
    const last = 19;
    const pressed = await gridCells(page, last, 6, 4);
    // A loop printing a line every 200 ms: every line scrolls the grid.
    await stream(page, 200, 1);
    // The finger goes down on "HERE"; the press is held by its cells.
    const before = await page.evaluate(
      ([x, y, last]) => {
        const row = document.querySelectorAll(
          ".hylla-term-text [data-term-row]",
        )[last];
        const held = window.__holdWordAt(window.__term, x, y);
        (window as unknown as { __held: unknown }).__held = held;
        (window as unknown as { __node: Node | null }).__node =
          row?.firstChild ?? null;
        return held !== null;
      },
      [
        pressed.left + pressed.width / 2,
        pressed.top + pressed.height / 2,
        last,
      ],
    );
    expect(before).toBe(true);
    // The long-press, then the lift: output arrives all the while.
    await page.waitForTimeout(700);
    const lifted = await page.evaluate(() => {
      const w = window as unknown as {
        __held: { select(): boolean; dispose(): void };
        __node: Node | null;
      };
      const replaced = w.__node?.isConnected === false;
      const selected = w.__held.select();
      w.__held.dispose();
      return { replaced, selected };
    });
    // Precondition: the press's row was laid again under the finger.
    expect(lifted).toEqual({ replaced: true, selected: true });
    expect((await selected(page)).page).toBe("HERE");
    expect(await copied(page)).toBe("HERE");

    // Output goes on; the selection stays on its word as it moves up.
    await page.waitForTimeout(500);
    await stopStream(page);
    expect((await selected(page)).page).toBe("HERE");
    expect(await copied(page)).toBe("HERE");
    const viewportY = await page.evaluate(
      () => window.__term.buffer.active.viewportY,
    );
    expect(viewportY).toBeGreaterThan(2);
    const box = await selectionBox(page);
    if (!box) throw new Error("nothing selected");
    const now = await gridCells(page, last - viewportY, 6, 4);
    expectOver(box, now);
    await page.screenshot({
      path: info.outputPath(
        `terminal-pressed-streaming-${info.project.name}.png`,
      ),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("on a full-screen program's screen, a held selection copies what its cells show", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    // A program on the other screen that asked for the mouse, as Claude Code does.
    await write(
      page,
      "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[H> pick this\r\nstatus 0",
    );
    await selectLaid(page, 0, "pick");
    // It redraws its whole screen, again and again; its status line ticks.
    for (let n = 1; n <= 5; n++) {
      await write(page, `\x1b[2J\x1b[H> pick this\r\nstatus ${n}`);
    }
    expect((await selected(page)).page).toBe("pick");
    // The words under the selection change: it copies what is shown now.
    await write(page, "\x1b[2J\x1b[H> PICK that\r\nstatus 6");
    expect((await selected(page)).page).toBe("PICK");
    expect(await copied(page)).toBe("PICK");
    const box = await selectionBox(page);
    if (!box) throw new Error("nothing selected");
    expectOver(box, await gridCells(page, 0, 2, 4));
    await page.screenshot({
      path: info.outputPath(
        `terminal-fullscreen-held-${info.project.name}.png`,
      ),
    });
    // Erased: the selection goes, visibly, and nothing stale is copied.
    await write(page, "\x1b[1;1H\x1b[2K");
    await expect.poll(() => selected(page)).toEqual({ page: "", grid: false });
    expect(await copied(page)).toBeNull();
    // Back from the program: nothing of its screen is held.
    await write(page, "\x1b[?1049l");
    expect(await copied(page)).toBeNull();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a held selection follows its words through a rotation", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    await selectLaid(page, 1, "WORD");
    // Turned on its side; the grid refitted narrower, "WORD" now split
    // across a wrap.
    await page.setViewportSize({ width: 667, height: 375 });
    await page.evaluate(() => window.__term.resize(12, 18));
    await write(page, "");
    // The highlight stands on both rows; Copy gives the wrapped line whole.
    expect(await copied(page)).toBe("WORD");
    expect((await selected(page)).page).toBe("W\nORD");
    expect(
      await page
        .locator(".hylla-term-text [data-term-row]")
        .nth(1)
        .textContent(),
    ).toBe("select the W");
    await page.screenshot({
      path: info.outputPath(`terminal-rotated-held-${info.project.name}.png`),
    });
    // Turned back: one row again, the same word.
    await page.setViewportSize({ width: 375, height: 667 });
    await page.evaluate(() => window.__term.resize(40, 20));
    await write(page, "");
    expect(await copied(page)).toBe("WORD");
    expect((await selected(page)).page).toBe("WORD");
    const box = await selectionBox(page);
    if (!box) throw new Error("nothing selected");
    const viewportY = await page.evaluate(
      () => window.__term.buffer.active.viewportY,
    );
    expectOver(box, await gridCells(page, 1 - viewportY, 11, 4));
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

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

  test("a hardware Cmd+C copies text selected over the grid, nothing focused", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    const written = await keepClipboardWrites(page);
    await selectLaid(page, 1, "WORD");
    await page.evaluate(() => (document.activeElement as HTMLElement)?.blur());

    await page.keyboard.press("Meta+c");
    await expect.poll(written).toEqual(["WORD"]);
    // The selection stays on its word, as the keys sheet's copy leaves it.
    expect((await selected(page)).page).toBe("WORD");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a hardware Cmd+C copies what a pointer drag selected", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    const written = await keepClipboardWrites(page);
    // A trackpad drag across "WORD" on the grid, as an iPad's pointer makes.
    const word = await gridCells(page, 1, 11, 4);
    const y = word.top + word.height / 2;
    await page.mouse.move(word.left + 1, y);
    await page.mouse.down();
    await page.mouse.move(word.left + word.width - 1, y, { steps: 5 });
    await page.mouse.up();

    await page.keyboard.press("Meta+c");
    // Whichever selection the drag made, the page's or the grid's own, the
    // key copies it once.
    await expect.poll(written).toEqual(["WORD"]);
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
