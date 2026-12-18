import type { Page, TestInfo } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { pressTab } from "./focus-tab";
import { picture } from "./picture";
import { expect, test } from "./strict-page";

/**
 * TEXT IN THE PHONE TERMINAL IS SELECTED BY THE APP ITSELF, in a real engine:
 * a hold on a word selects it in the terminal's own selection, two handles
 * drawn by the app widen it, a bar offers Copy and Select all, and a tap
 * elsewhere ends it. It holds while a full-screen program that asked for the
 * mouse repaints the selected rows, and nothing of it reaches that program.
 *
 * The touches are made as the phone's own specs make them: touch events sent
 * where the finger lands, and on to where it started, as iOS sends them.
 * What a copy writes is kept by the page's own clipboard stand-in; the
 * machine's clipboard is never read or written.
 *
 * The old way, text laid over the grid for iOS to select, is
 * `phone-terminal-select.spec.ts`.
 */

function phoneOnly(info: TestInfo): void {
  test.skip(
    !info.project.name.endsWith("375x667"),
    "a phone-sized page only; each engine at that size runs it",
  );
}

const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

const LINES = [
  "$ claude",
  "select the WORD here",
  "界 wide then WORD too",
  ...Array.from({ length: 10 }, (_, i) => `line ${i}`),
];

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

/** The middle of cell (col, row) of the grid as drawn. */
function cellMiddle(page: Page, col: number, row: number): Promise<Point> {
  return page.evaluate(
    ([col, row]) => {
      const term = window.__term;
      const r = term.element
        ?.querySelector(".xterm-screen")
        ?.getBoundingClientRect();
      if (!r) throw new Error("no screen");
      const w = r.width / term.cols;
      const h = r.height / term.rows;
      return { x: r.left + (col + 0.5) * w, y: r.top + (row + 0.5) * h };
    },
    [col, row] as const,
  );
}

/** One drawn row's height. */
function rowHeight(page: Page): Promise<number> {
  return page.evaluate(() => {
    const term = window.__term;
    const r = term.element
      ?.querySelector(".xterm-screen")
      ?.getBoundingClientRect();
    if (!r) throw new Error("no screen");
    return r.height / term.rows;
  });
}

/**
 * A touch at `at`: sent to what lies under the finger as it lands, and every
 * later event of the same touch to that same element, as iOS does. True when
 * the page let the event's default go ahead.
 */
function send(page: Page, kind: string, at: Point): Promise<boolean> {
  return page.evaluate(
    ([kind, at]) => {
      const w = window as unknown as { __touched?: Element };
      if (kind === "touchstart") {
        w.__touched = document.elementFromPoint(at.x, at.y) ?? document.body;
      }
      const target = w.__touched ?? document.body;
      const point = { clientX: at.x, clientY: at.y, target };
      const e = new Event(kind, { bubbles: true, cancelable: true });
      const touches = kind === "touchend" ? [] : [point];
      Object.defineProperty(e, "touches", { value: touches });
      Object.defineProperty(e, "changedTouches", { value: [point] });
      return target.dispatchEvent(e);
    },
    [kind, at] as const,
  );
}

/** A finger held still at `at` past a long-press, then lifted. */
async function hold(page: Page, at: Point): Promise<void> {
  await send(page, "touchstart", at);
  await page.waitForTimeout(700);
  await send(page, "touchend", at);
}

/** A short tap at `at`; true when the page let its lift's default happen. */
async function tap(page: Page, at: Point): Promise<boolean> {
  await send(page, "touchstart", at);
  return send(page, "touchend", at);
}

const handles = (page: Page) => page.getByTestId("terminal-selection-handle");
const bar = (page: Page) => page.getByTestId("terminal-selection-bar");

/** The middle of the handle that is now the selection's `end`. */
async function handleAt(page: Page, end: "start" | "end"): Promise<Point> {
  const box = await page
    .locator(`[data-testid="terminal-selection-handle"][data-end="${end}"]`)
    .boundingBox();
  if (!box) throw new Error(`no ${end} handle`);
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
}

/** Drags from `from` to `to` in `steps` moves, a frame apart. */
async function drag(page: Page, from: Point, to: Point, steps = 6) {
  await send(page, "touchstart", from);
  for (let i = 1; i <= steps; i++) {
    await send(page, "touchmove", {
      x: from.x + ((to.x - from.x) * i) / steps,
      y: from.y + ((to.y - from.y) * i) / steps,
    });
    await page.evaluate(
      () => new Promise<void>((done) => requestAnimationFrame(() => done())),
    );
  }
  await send(page, "touchend", to);
}

const selection = (page: Page) =>
  page.evaluate(() => window.__term.getSelection());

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

/**
 * A full-screen program repainting rows 0 to 2 every `ms`: each row erased,
 * left empty for a write, then drawn again, and a status line ticking.
 */
function repaint(page: Page, ms: number) {
  return page.evaluate((ms) => {
    let tick = 0;
    const id = setInterval(() => {
      const term = window.__term;
      term.write("\x1b[1;1H\x1b[2K\x1b[2;1H\x1b[2K\x1b[3;1H\x1b[2K");
      term.write(
        `\x1b[1;1H> pick this\x1b[2;1Hsecond row here\x1b[3;1Hthird row\x1b[6;1H\x1b[2Kstatus ${tick++}`,
      );
    }, ms);
    (window as unknown as { __stop: () => void }).__stop = () =>
      clearInterval(id);
  }, ms);
}

async function stopRepaint(page: Page): Promise<void> {
  await page.evaluate(() =>
    (window as unknown as { __stop: () => void }).__stop(),
  );
  await write(page, "");
}

const sent = (page: Page) => page.evaluate(() => window.__sent.slice());

test.describe("the app's own touch selection in the phone terminal", () => {
  test.describe.configure({ timeout: 90_000 });

  test("a hold on a word selects it, with two handles and the bar", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    await hold(page, await cellMiddle(page, 12, 1));
    await expect(handles(page)).toHaveCount(2);
    await expect(handles(page).first()).toBeVisible();
    await expect(handles(page).last()).toBeVisible();
    await expect(bar(page)).toBeVisible();
    await expect(bar(page).getByRole("button")).toHaveText([
      "Copy",
      "Select all",
    ]);
    expect(await selection(page)).toBe("WORD");
    await expect(
      page.getByRole("button", { name: "Start of selection" }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "End of selection" }),
    ).toBeVisible();
    // The handles stand at the word's two ends.
    const start = await handleAt(page, "start");
    const end = await handleAt(page, "end");
    const first = await cellMiddle(page, 11, 1);
    const last = await cellMiddle(page, 14, 1);
    const half = (last.x - first.x) / 6;
    expect(Math.abs(start.x - (first.x - half))).toBeLessThanOrEqual(2);
    expect(Math.abs(end.x - (last.x + half))).toBeLessThanOrEqual(2);
    expect(start.y).toBeLessThan(first.y);
    expect(end.y).toBeGreaterThan(last.y);
    await picture(page, info, "own-select-word");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("dragging the end handle two rows down selects the block; Copy writes exactly it", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    const written = await keepClipboardWrites(page);
    await hold(page, await cellMiddle(page, 12, 1));
    await expect(bar(page)).toBeVisible();
    const from = await handleAt(page, "end");
    const h = await rowHeight(page);
    await drag(page, from, { x: from.x, y: from.y + 2 * h });
    const expected = "WORD here\n界 wide then WORD too\nline 0";
    await expect.poll(() => selection(page)).toBe(expected);
    await picture(page, info, "own-select-block");
    await bar(page).getByRole("button", { name: "Copy" }).click();
    await expect.poll(written).toEqual([expected]);
    // Copied, the selection ends, as a phone's own Copy ends it.
    await expect(handles(page)).toHaveCount(0);
    expect(await selection(page)).toBe("");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("holds while a full-screen program repaints its rows, and sends it nothing", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    const written = await keepClipboardWrites(page);
    // A program on the other screen that asked for the mouse, as Claude Code.
    await write(
      page,
      "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[H> pick this\r\nsecond row here\r\nthird row",
    );
    await page.evaluate(() => {
      window.__sent.length = 0;
    });
    await repaint(page, 100);
    await hold(page, await cellMiddle(page, 3, 0));
    await expect(bar(page)).toBeVisible();
    expect(await selection(page)).toBe("pick");
    const from = await handleAt(page, "end");
    const h = await rowHeight(page);
    // Down a row, to the boundary after "second".
    const a = await cellMiddle(page, 5, 1);
    const b = await cellMiddle(page, 6, 1);
    await drag(page, from, { x: (a.x + b.x) / 2, y: from.y + h });
    const expected = "pick this\nsecond";
    await expect.poll(() => selection(page)).toBe(expected);
    // Repainted ten times over; still the same cells.
    await page.waitForTimeout(1000);
    expect(await selection(page)).toBe(expected);
    await picture(page, info, "own-select-fullscreen");
    await bar(page).getByRole("button", { name: "Copy" }).click();
    await expect.poll(written).toEqual([expected]);
    await stopRepaint(page);
    // Neither the hold, nor the drag, nor Copy reached the program.
    expect(await sent(page)).toEqual([]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a handle held at the bottom edge scrolls the history and widens", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    const lines = Array.from({ length: 80 }, (_, i) => `row ${i} here`);
    await mount(page, lines);
    await page.evaluate(() => window.__term.scrollLines(-30));
    const top = await page.evaluate(
      () => window.__term.buffer.active.viewportY,
    );
    await hold(page, await cellMiddle(page, 1, 2));
    await expect(bar(page)).toBeVisible();
    const from = await handleAt(page, "end");
    const bottom = await page.evaluate(() => {
      const r = window.__term.element
        ?.querySelector(".xterm-screen")
        ?.getBoundingClientRect();
      return r?.bottom ?? 0;
    });
    await send(page, "touchstart", from);
    await send(page, "touchmove", { x: from.x, y: bottom - 3 });
    await page.waitForTimeout(800);
    const moved = await page.evaluate(
      () => window.__term.buffer.active.viewportY,
    );
    await send(page, "touchend", { x: from.x, y: bottom - 3 });
    // Scrolled, at about one row each 80 ms: never a jump.
    expect(moved).toBeGreaterThan(top + 3);
    expect(moved).toBeLessThanOrEqual(top + 14);
    // Widened past the rows that were shown when the drag began.
    const held = await page.evaluate(() => window.__held());
    expect(held?.end.line ?? 0).toBeGreaterThan(top + 19);
    expect((await selection(page)).split("\n").length).toBeGreaterThan(18);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  for (const width of [320, 375]) {
    for (const scheme of ["light", "dark"] as const) {
      test(`handles and bar are finger-sized, named, on screen and clean under axe, ${width} px ${scheme}`, async ({
        page,
      }, info) => {
        phoneOnly(info);
        const errors = collectBrowserErrors(page);
        await page.setViewportSize({ width, height: 667 });
        await page.emulateMedia({ colorScheme: scheme });
        await mount(page);
        await page.evaluate(
          (dark) => document.documentElement.classList.toggle("dark", dark),
          scheme === "dark",
        );
        // A word at the right edge, so the bar has to keep itself on screen.
        await write(
          page,
          "\x1b[5;1H\x1b[2K                          far right",
        );
        await hold(page, await cellMiddle(page, 33, 4));
        await expect(bar(page)).toBeVisible();
        expect(await selection(page)).toBe("right");
        for (const el of [
          ...(await handles(page).all()),
          ...(await bar(page).getByRole("button").all()),
        ]) {
          const box = await el.boundingBox();
          expect(box?.width ?? 0).toBeGreaterThanOrEqual(44);
          expect(box?.height ?? 0).toBeGreaterThanOrEqual(44);
          expect(
            (await el.getAttribute("aria-label")) ?? (await el.textContent()),
          ).toBeTruthy();
        }
        const box = await bar(page).boundingBox();
        expect(box?.x ?? -1).toBeGreaterThanOrEqual(0);
        expect((box?.x ?? 0) + (box?.width ?? 0)).toBeLessThanOrEqual(width);
        expect(
          await page.evaluate(
            () =>
              document.documentElement.scrollWidth <=
              document.documentElement.clientWidth,
          ),
        ).toBe(true);
        // Focus reaches the bar's buttons and the handles, with a ring drawn.
        await bar(page).getByRole("button", { name: "Copy" }).focus();
        await pressTab(page);
        await expect(
          bar(page).getByRole("button", { name: "Select all" }),
        ).toBeFocused();
        const scan = await new AxeBuilder({ page })
          .include('[data-testid="terminal-selection-bar"]')
          .include('[data-testid="terminal-selection-handle"]')
          .withTags(WCAG_TAGS)
          .analyze();
        expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
        await picture(page, info, `own-select-${width}-${scheme}`);
        expect(errors, errors.join("\n")).toHaveLength(0);
      });
    }
  }

  test("a tap elsewhere ends it, and reaches neither the program nor a click", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    await write(page, "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[Hhello world");
    await page.evaluate(() => {
      window.__sent.length = 0;
    });
    await hold(page, await cellMiddle(page, 1, 0));
    await expect(bar(page)).toBeVisible();
    const lifted = await tap(page, await cellMiddle(page, 20, 10));
    expect(lifted).toBe(false);
    await expect(handles(page)).toHaveCount(0);
    await expect(bar(page)).toHaveCount(0);
    expect(await selection(page)).toBe("");
    expect(await sent(page)).toEqual([]);
    // A hold on empty space is the Paste offer, as before.
    await hold(page, await cellMiddle(page, 30, 12));
    expect(await page.evaluate(() => window.__emptyHolds)).toBe(1);
    await expect(handles(page)).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
