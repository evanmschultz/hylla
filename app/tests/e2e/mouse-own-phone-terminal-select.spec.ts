import type { Page, TestInfo } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { picture } from "./picture";
import { expect, test } from "./strict-page";

/**
 * A MOUSE OR TRACKPAD SELECTS IN THE PHONE TERMINAL, in a real engine, while
 * its program has taken the mouse as Claude Code takes it: a drag with the
 * primary button selects in the app's own selection, under the pointer, and
 * sends the program nothing; Cmd+C and the bar's Copy copy it. A click
 * without a drag and the wheel are still the program's. With the mouse not
 * taken, xterm's own drag selects, as before.
 *
 * Real pointer moves (`page.mouse`), on an iPad-sized page. What a copy
 * writes is kept by the page's own clipboard stand-in; the machine's
 * clipboard is never read or written. The finger's ways are held in
 * `own-phone-terminal-select.spec.ts`, on the same mount.
 */

function ipadOnly(info: TestInfo): void {
  test.skip(
    !info.project.name.endsWith("768x1024"),
    "an iPad-sized page only; each engine at that size runs it",
  );
}

const LINES = [
  "$ claude",
  "select the WORD here",
  "界 wide then WORD too",
  ...Array.from({ length: 10 }, (_, i) => `line ${i}`),
];

/** A program that asked for the mouse, as Claude Code asks, on the normal screen. */
const MOUSE_ON = "\x1b[?1002h\x1b[?1006h";

async function mount(page: Page, lines = LINES): Promise<void> {
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.evaluate(() => document.fonts.ready);
  await page.addScriptTag({
    type: "module",
    content: `import { mountTerminalTouchSelect } from "/tests/e2e/mount/terminalTouchSelect.tsx"; mountTerminalTouchSelect(${JSON.stringify(lines)});`,
  });
  await page.waitForFunction(() => window.__term !== undefined, null, {
    timeout: 30_000,
  });
}

type Point = { x: number; y: number };

/** Where on the page (col, row) of the grid is: its left edge plus `dx` of a cell. */
function cellPoint(
  page: Page,
  col: number,
  row: number,
  dx: number,
): Promise<Point> {
  return page.evaluate(
    ([col, row, dx]) => {
      const term = window.__term;
      const r = term.element
        ?.querySelector(".xterm-screen")
        ?.getBoundingClientRect();
      if (!r) throw new Error("no screen");
      const w = r.width / term.cols;
      const h = r.height / term.rows;
      return { x: r.left + (col + dx) * w, y: r.top + (row + 0.5) * h };
    },
    [col, row, dx] as const,
  );
}

/** The boundary before cell (col, row): where a selection starts or ends. */
const boundary = (page: Page, col: number, row: number) =>
  cellPoint(page, col, row, 0.1);
/** The middle of cell (col, row). */
const middle = (page: Page, col: number, row: number) =>
  cellPoint(page, col, row, 0.5);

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

/** The program takes the mouse; what it was sent so far is forgotten. */
async function takeMouse(page: Page): Promise<void> {
  await write(page, MOUSE_ON);
  await page.evaluate(() => {
    window.__sent.length = 0;
  });
}

/** Has the page's web clipboard keep what it is given, in place of the machine's. */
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

const handles = (page: Page) => page.getByTestId("terminal-selection-handle");
const bar = (page: Page) => page.getByTestId("terminal-selection-bar");
const selection = (page: Page) =>
  page.evaluate(() => window.__term.getSelection());
const sent = (page: Page) => page.evaluate(() => window.__sent.slice());
const held = (page: Page) => page.evaluate(() => window.__held());

/** A primary-button drag from `from` to `to`, the button left down. */
async function dragTo(page: Page, from: Point, to: Point): Promise<void> {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps: 8 });
  await page.evaluate(
    () => new Promise<void>((done) => requestAnimationFrame(() => done())),
  );
}

test.describe("a mouse in the phone terminal", () => {
  test.describe.configure({ timeout: 90_000 });

  test("a drag over a program that took the mouse selects under the pointer, and sends it nothing", async ({
    page,
  }, info) => {
    ipadOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    await takeMouse(page);
    await dragTo(page, await boundary(page, 0, 1), await boundary(page, 10, 1));
    // Under the pointer while it moves: no handle, no bar.
    await expect.poll(() => selection(page)).toBe("select the");
    await expect(bar(page)).toBeHidden();
    for (const h of await handles(page).all()) await expect(h).toBeHidden();
    await picture(page, info, "mouse-select-dragging");
    await page.mouse.up();
    // Lifted: the handles and the bar, so Copy is there without a keyboard.
    await expect(bar(page)).toBeVisible();
    await expect(handles(page)).toHaveCount(2);
    await expect(handles(page).first()).toBeVisible();
    await expect(handles(page).last()).toBeVisible();
    expect(await selection(page)).toBe("select the");
    expect(await held(page)).toEqual({
      start: { line: 1, col: 0 },
      end: { line: 1, col: 10 },
    });
    await picture(page, info, "mouse-select-lifted");
    // Not a press, a motion or a release report; nothing else either.
    expect(await sent(page)).toEqual([]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a drag across rows selects the block; Cmd+C copies it, and so does Copy", async ({
    page,
  }, info) => {
    ipadOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    const written = await keepClipboardWrites(page);
    await takeMouse(page);
    await dragTo(page, await boundary(page, 11, 1), await boundary(page, 6, 3));
    await page.mouse.up();
    const expected = "WORD here\n界 wide then WORD too\nline 0";
    await expect.poll(() => selection(page)).toBe(expected);
    await page.keyboard.press("Meta+c");
    await expect.poll(written).toEqual([expected]);
    // Cmd+C keeps the selection, as on the Mac.
    expect(await held(page)).not.toBeNull();
    await bar(page).getByRole("button", { name: "Copy" }).click();
    await expect.poll(written).toEqual([expected, expected]);
    await expect(handles(page)).toHaveCount(0);
    expect(await sent(page)).toEqual([]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a click is still the program's: its press and its release, in order", async ({
    page,
  }, info) => {
    ipadOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    await takeMouse(page);
    const at = await middle(page, 3, 1);
    await page.mouse.click(at.x, at.y);
    await expect
      .poll(() => sent(page).then((s) => s.join("")))
      .toBe("\x1b[<0;4;2M\x1b[<0;4;2m");
    expect(await held(page)).toBeNull();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a click while a selection is held ends it and sends nothing", async ({
    page,
  }, info) => {
    ipadOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    await takeMouse(page);
    await dragTo(page, await boundary(page, 0, 1), await boundary(page, 6, 1));
    await page.mouse.up();
    await expect(bar(page)).toBeVisible();
    const at = await middle(page, 20, 8);
    await page.mouse.click(at.x, at.y);
    await expect(handles(page)).toHaveCount(0);
    await expect(bar(page)).toHaveCount(0);
    expect(await selection(page)).toBe("");
    expect(await sent(page)).toEqual([]);
    // The next click is the program's again.
    await page.mouse.click(at.x, at.y);
    await expect
      .poll(() => sent(page).then((s) => s.join("")))
      .toBe("\x1b[<0;21;9M\x1b[<0;21;9m");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("held at the bottom edge, the history scrolls under the pointer and the selection widens", async ({
    page,
  }, info) => {
    ipadOnly(info);
    const errors = collectBrowserErrors(page);
    const lines = Array.from({ length: 80 }, (_, i) => `row ${i} here`);
    await mount(page, lines);
    await takeMouse(page);
    await page.evaluate(() => window.__term.scrollLines(-30));
    const top = await page.evaluate(
      () => window.__term.buffer.active.viewportY,
    );
    const bottom = await page.evaluate(() => {
      const r = window.__term.element
        ?.querySelector(".xterm-screen")
        ?.getBoundingClientRect();
      return r?.bottom ?? 0;
    });
    const from = await boundary(page, 0, 2);
    await dragTo(page, from, { x: from.x + 40, y: bottom - 3 });
    await page.waitForTimeout(800);
    const moved = await page.evaluate(
      () => window.__term.buffer.active.viewportY,
    );
    await page.mouse.up();
    // About one row each 80 ms: never a jump.
    expect(moved).toBeGreaterThan(top + 3);
    expect(moved).toBeLessThanOrEqual(top + 14);
    const range = await held(page);
    expect(range?.start).toEqual({ line: top + 2, col: 0 });
    expect(range?.end.line ?? 0).toBeGreaterThan(top + 19);
    expect(await sent(page)).toEqual([]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("the wheel is still the program's", async ({ page }, info) => {
    ipadOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    await takeMouse(page);
    const at = await middle(page, 5, 5);
    await page.mouse.move(at.x, at.y);
    await page.mouse.wheel(0, 200);
    await expect
      .poll(() => sent(page).then((s) => s.join("")))
      .toMatch(/^(\x1b\[<65;6;6M)+$/);
    expect(await held(page)).toBeNull();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("with the mouse not taken, xterm's own drag selects, as before", async ({
    page,
  }, info) => {
    ipadOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    await dragTo(page, await boundary(page, 0, 1), await middle(page, 9, 1));
    await page.mouse.up();
    await expect.poll(() => selection(page)).toMatch(/^select th/);
    // Not the app's selection: no handles, no bar.
    expect(await held(page)).toBeNull();
    await expect(handles(page)).toHaveCount(0);
    expect(await sent(page)).toEqual([]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
