import type { Page, TestInfo } from "@playwright/test";
import {
  ALWAYS_TEXT,
  readClaudeCodeSession,
} from "../fixtures/claude-code-session/session";
import { collectBrowserErrors } from "./console-collectors";
import { picture } from "./picture";
import { expect, test } from "./strict-page";

/**
 * SELECTING WHILE CLAUDE CODE STREAMS, in a real engine, from a real session
 * recorded at 100 by 40 (`tests/fixtures/claude-code-session`): the program
 * has the mouse (?1003h, ?1006h) on the other screen and repaints it many
 * times a second. A mouse drag selects under the pointer with no lag a
 * person sees, the program hears none of it, and Cmd+C writes what was
 * selected. A finger's hold, a handle's drag and the bar's Copy work too.
 *
 * The recording's first 15 s (the trust prompt and the typed prompt) are
 * written at once; from there on each frame is written at its recorded time,
 * which is the seven seconds of streamed output the gestures run in. The
 * replay pauses only for the instant a copy is checked, so "the text on
 * screen" names one moment. What a copy writes is kept by the page's own
 * clipboard stand-in; the machine's clipboard is never read or written.
 */

function landscapeOnly(info: TestInfo): void {
  test.skip(
    !info.project.name.endsWith("1280x800"),
    "a page wide enough for 100 columns; each engine at that size runs it",
  );
}

/** Where the recording's streamed output begins. */
const STREAM_FROM_MS = 15_000;
/** The worst wait, from a pointer move to the cell under it selected. */
const WORST_MS = 100;
/** Any mouse report a program could be sent: SGR, or the old X10 form. */
const MOUSE_REPORT = /\x1b\[<\d+;\d+;\d+[Mm]|\x1b\[M/;

async function mount(page: Page): Promise<void> {
  const rec = readClaudeCodeSession();
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.evaluate(() => document.fonts.ready);
  await page.addScriptTag({
    type: "module",
    content: `import { mountTerminalTouchSelect } from "/tests/e2e/mount/terminalTouchSelect.tsx"; mountTerminalTouchSelect([], ${JSON.stringify({ cols: rec.cols, rows: rec.rows })});`,
  });
  await page.waitForFunction(() => window.__term !== undefined, null, {
    timeout: 30_000,
  });
  await page.evaluate(
    ([frames, from]) => {
      const bytes = (b64: string) =>
        Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const term = window.__term;
      const r = {
        paused: false,
        done: false,
        next: 0,
        start: performance.now() - from,
        pausedAt: 0,
        timer: 0,
      };
      const run = () => {
        r.timer = 0;
        if (r.paused) return;
        const now = performance.now() - r.start;
        while (r.next < frames.length && frames[r.next].ms <= now) {
          term.write(bytes(frames[r.next].data));
          r.next++;
        }
        if (r.next >= frames.length) {
          r.done = true;
          return;
        }
        const wait = frames[r.next].ms - (performance.now() - r.start);
        r.timer = window.setTimeout(run, Math.max(0, wait));
      };
      (window as unknown as { __replay: unknown }).__replay = {
        state: r,
        pause() {
          r.paused = true;
          r.pausedAt = performance.now();
          if (r.timer) clearTimeout(r.timer);
          r.timer = 0;
          return new Promise<void>((done) => term.write("", () => done()));
        },
        resume() {
          r.start += performance.now() - r.pausedAt;
          r.paused = false;
          run();
        },
      };
      run();
    },
    [rec.frames, STREAM_FROM_MS] as const,
  );
}

type Replay = {
  state: { next: number; done: boolean };
  pause(): Promise<void>;
  resume(): void;
};

const pause = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { __replay: Replay }).__replay.pause(),
  );
const resume = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { __replay: Replay }).__replay.resume(),
  );
/** How many of the recording's frames are written so far. */
const framesWritten = (page: Page) =>
  page.evaluate(
    () => (window as unknown as { __replay: Replay }).__replay.state.next,
  );

/** Frames the recording writes a second while it streams, at the least. */
const STREAMING_PER_S = 5;

/** Waits until the program has written more output than now. */
async function moreOutput(page: Page): Promise<void> {
  const at = await page.evaluate(
    () => (window as unknown as { __replay: Replay }).__replay.state.next,
  );
  await page.waitForFunction(
    (at) =>
      (window as unknown as { __replay: Replay }).__replay.state.next > at,
    at,
  );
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

/**
 * The text the grid shows now between the held selection's ends, read from
 * the buffer itself as xterm reads a selection: rows trimmed at their right,
 * a wrapped row joined to the one before.
 */
const heldText = (page: Page) =>
  page.evaluate(() => {
    const range = window.__held();
    if (!range) return null;
    const term = window.__term;
    const buf = term.buffer.active;
    const rows: string[] = [];
    for (let y = range.start.line; y <= range.end.line; y++) {
      const line = buf.getLine(y);
      if (!line) continue;
      const from = y === range.start.line ? range.start.col : 0;
      const to = y === range.end.line ? range.end.col : term.cols;
      const text = line.translateToString(true, from, to);
      if (y > range.start.line && line.isWrapped) rows[rows.length - 1] += text;
      else rows.push(text);
    }
    return rows.map((r) => r.replace(/ /g, " ")).join("\n");
  });

type Point = { x: number; y: number };

/** Where on the page (col, row) of the grid is: its left edge plus `dx` of a cell. */
function cellPoint(
  page: Page,
  col: number,
  row: number,
  dx = 0.1,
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

/** A shown row with a run of letters in it now, and where the run starts. */
function wordRow(page: Page): Promise<{ row: number; col: number } | null> {
  return page.evaluate(() => {
    const term = window.__term;
    const buf = term.buffer.active;
    for (let row = 2; row < term.rows - 2; row++) {
      const text = buf.getLine(buf.viewportY + row)?.translateToString() ?? "";
      const m = /[A-Za-z]{4,}/.exec(text);
      if (m) return { row, col: m.index + 1 };
    }
    return null;
  });
}

type Cell = NonNullable<ReturnType<Window["__cellAt"]>>;
type Move = {
  id: number;
  arrivedAt: number;
  target: Cell | null;
  endpointAtArrival: Cell | null;
  // First sample showing this move's target, not the time of mutation or paint.
  stateSeenAtSelect: number | null;
  targetSeenAt: number | null;
  observedAt: number | null;
  viaMove: number | null;
  source: "selection-notification" | "animation-frame" | null;
};

declare global {
  interface Window {
    __dragMoves?: Move[];
    __releaseDragMove?: () => void;
  }
}

async function timeMoves(page: Page, holdOne = false): Promise<void> {
  await page.evaluate((holdOne) => {
    const moves: Move[] = [];
    window.__dragMoves = moves;
    let next = 0;
    const check = (source: NonNullable<Move["source"]>) => {
      if (next === moves.length) return;
      const endpoint = window.__ends()?.b;
      if (!endpoint) return;
      for (let i = moves.length - 1; i >= next; i--) {
        const match = moves[i];
        if (
          match.target?.line !== endpoint.line ||
          match.target.col !== endpoint.col
        )
          continue;
        const now = performance.now();
        match.targetSeenAt = now;
        // An overtaken move keeps its full wait but has no sample of its own target.
        for (; next <= i; next++) {
          Object.assign(moves[next], {
            observedAt: now,
            source,
            viaMove: match.id,
          });
        }
        return;
      }
    };
    // At the renderer boundary, held cells have already changed. This is an
    // upper bound on the mutation time, not evidence that pixels were painted.
    const term = window.__term;
    const select = term.select.bind(term);
    term.select = (...args) => {
      const end = window.__ends()?.b;
      const m = moves.at(-1);
      if (
        m &&
        end &&
        m.observedAt === null &&
        m.stateSeenAtSelect === null &&
        m.target?.col === end.col &&
        m.target.line === end.line &&
        (m.endpointAtArrival?.col !== end.col ||
          m.endpointAtArrival.line !== end.line)
      ) {
        m.stateSeenAtSelect = performance.now();
      }
      select(...args);
    };
    let released: MouseEvent | undefined;
    addEventListener(
      "mousemove",
      (event) => {
        if (!(event.buttons & 1) || event === released) return;
        const arrivedAt = performance.now();
        moves.push({
          id: moves.length + 1,
          arrivedAt,
          target: window.__cellAt(event.clientX, event.clientY),
          endpointAtArrival: window.__ends()?.b ?? null,
          stateSeenAtSelect: null,
          targetSeenAt: null,
          observedAt: null,
          viaMove: null,
          source: null,
        });
        if (!holdOne || moves.length !== 2) return;
        // Installed before mouse-down binds the real drag listener. Hold the input,
        // not the sampler: frames and selection notifications continue normally.
        event.stopImmediatePropagation();
        const target = event.target;
        window.__releaseDragMove = () => {
          released = new MouseEvent("mousemove", {
            bubbles: true,
            cancelable: true,
            buttons: event.buttons,
            clientX: event.clientX,
            clientY: event.clientY,
          });
          target?.dispatchEvent(released);
          delete window.__releaseDragMove;
        };
      },
      true,
    );
    window.__term.onSelectionChange(() => check("selection-notification"));
    const tick = () => {
      check("animation-frame");
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }, holdOne);
}

function lateMoves(moves: Move[]): number[] {
  return moves
    .filter(
      (m) => m.observedAt !== null && m.observedAt - m.arrivedAt > WORST_MS,
    )
    .map((m) => m.id);
}

async function attachMoves(moves: Move[], info: TestInfo) {
  const waits = moves.flatMap((m) =>
    m.observedAt === null ? [] : [m.observedAt - m.arrivedAt],
  );
  waits.sort((a, b) => a - b);
  const summary = {
    moves: waits.length,
    unresolved: moves.length - waits.length,
    medianMs: waits[Math.floor(waits.length / 2)] ?? null,
    worstMs: waits.at(-1) ?? null,
  };
  console.log(`[${info.project.name}] pointer to selection:`, summary);
  await info.attach("pointer-to-selection.json", {
    body: JSON.stringify(
      {
        ...summary,
        limitMs: WORST_MS,
        lateMoves: lateMoves(moves),
        ordered: moves,
      },
      null,
      2,
    ),
    contentType: "application/json",
  });
}

const sent = (page: Page) => page.evaluate(() => window.__sent.slice());

/**
 * A touch at `at`: sent to what lies under the finger as it lands, and every
 * later event of the same touch to that same element, as iOS does.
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

const bar = (page: Page) => page.getByTestId("terminal-selection-bar");

test.describe("selecting while a real Claude Code session streams", () => {
  test.describe.configure({ timeout: 120_000 });

  const judged = new WeakMap<Page, Move[]>();
  test.afterEach(async ({ page }, info) => {
    if (info.status === "skipped") return;
    const moves =
      judged.get(page) ?? (await page.evaluate(() => window.__dragMoves));
    if (moves) await attachMoves(moves, info);
  });

  test("a mouse drag keeps up, sends the program nothing, and Cmd+C writes what it held", async ({
    page,
  }, info) => {
    landscapeOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    const written = await keepClipboardWrites(page);
    await moreOutput(page);
    await timeMoves(page);
    // Cells the program repaints all through its stream and never leaves
    // blank, so the copy below reads text at whatever moment this engine's
    // timing lands on. Another row may be blank for seconds (row 10 is, while
    // the program thinks).
    const { row, from: fromCol, to: toCol } = ALWAYS_TEXT;
    const from = await cellPoint(page, fromCol, row);
    const to = await cellPoint(page, toCol, row);
    // A move with no button is the program's to hear (?1003h): that one is
    // before the drag, and what it was sent is forgotten.
    await page.mouse.move(from.x, from.y);
    await page.evaluate(() => {
      window.__sent.length = 0;
    });
    const began = { frames: await framesWritten(page), at: Date.now() };
    await page.mouse.down();
    const steps = 40;
    for (let i = 1; i <= steps; i++) {
      await page.mouse.move(
        from.x + ((to.x - from.x) * i) / steps,
        from.y + (i % 3) - 1,
      );
      await page.waitForTimeout(16);
    }
    await page.mouse.up();
    await page.evaluate(
      () => new Promise<void>((done) => requestAnimationFrame(() => done())),
    );
    // Output went on under the whole drag.
    const seconds = (Date.now() - began.at) / 1000;
    expect(await framesWritten(page)).toBeGreaterThanOrEqual(
      began.frames + Math.floor(STREAMING_PER_S * seconds),
    );
    const moves = await page.evaluate(() => window.__dragMoves ?? []);
    judged.set(page, moves);
    expect(
      moves.filter((m) => m.observedAt !== null).length,
    ).toBeGreaterThanOrEqual(steps - 2);
    expect(moves.filter((m) => m.observedAt === null)).toEqual([]);
    expect(lateMoves(moves)).toEqual([]);
    // Under the pointer: from where it went down to where it came up.
    expect(await page.evaluate(() => window.__held())).toEqual({
      start: await page.evaluate(([x, y]) => window.__cellAt(x, y), [
        from.x,
        from.y,
      ] as const),
      end: await page.evaluate(([x, y]) => window.__cellAt(x, y), [
        to.x,
        to.y,
      ] as const),
    });
    // Not one mouse report reached the program.
    expect((await sent(page)).filter((d) => MOUSE_REPORT.test(d))).toEqual([]);
    await picture(page, info, "replay-mouse-select");
    // One moment: what the grid shows between the ends, and Cmd+C then. The
    // pause waits until xterm has parsed every write it was given; a range
    // still held means the other screen is still up, so its cells hold text.
    await pause(page);
    const expected = await heldText(page);
    expect(expected).toBeTruthy();
    await page.keyboard.press("Meta+c");
    await expect.poll(written).toEqual([expected]);
    await resume(page);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("one held-back selection change exceeds the drag limit", async ({
    page,
  }, info) => {
    landscapeOnly(info);
    await mount(page);
    await keepClipboardWrites(page);
    await moreOutput(page);
    await timeMoves(page, true);
    const { row, from, to } = ALWAYS_TEXT;
    const start = await cellPoint(page, from, row);
    const end = await cellPoint(page, to, row);
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    await page.mouse.move((start.x + end.x) / 2, start.y);
    await page.waitForFunction(
      () => window.__dragMoves?.[0]?.targetSeenAt != null,
    );
    const established = await page.evaluate(() => window.__ends()?.b);
    expect(established).toBeTruthy();
    await page.mouse.move(end.x, end.y);
    await page.waitForFunction((limit) => {
      const m = window.__dragMoves?.[1];
      return m && performance.now() - m.arrivedAt > limit;
    }, WORST_MS);
    expect(await page.evaluate(() => window.__ends()?.b)).toEqual(established);
    await page.evaluate(() => window.__releaseDragMove!());
    // No other move or release can supply the expected endpoint.
    await page.waitForFunction(
      () => window.__dragMoves?.[1]?.targetSeenAt != null,
    );
    const moves = await page.evaluate(() => window.__dragMoves ?? []);
    judged.set(page, moves);
    expect(moves).toHaveLength(2);
    expect(moves[1].endpointAtArrival).toEqual(established);
    expect(moves[1].target).not.toBeNull();
    expect(moves[1].target).not.toEqual(established);
    expect(await page.evaluate(() => window.__ends()?.b)).toEqual(
      moves[1].target,
    );
    expect(lateMoves(moves)).toEqual([2]);
    await page.mouse.up();
  });

  test("a finger's hold, a handle's drag and the bar's Copy work while it streams", async ({
    page,
  }, info) => {
    landscapeOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page);
    const written = await keepClipboardWrites(page);
    await moreOutput(page);
    const began = await framesWritten(page);
    // The words move as the program repaints: a hold that found none, because
    // its word went while the finger was down, is held again elsewhere.
    for (let tries = 0; tries < 5; tries++) {
      const word = await wordRow(page);
      if (!word) {
        await moreOutput(page);
        continue;
      }
      const at = await cellPoint(page, word.col, word.row, 0.5);
      await send(page, "touchstart", at);
      await page.waitForTimeout(700);
      await send(page, "touchend", at);
      if (await page.evaluate(() => window.__held() !== null)) break;
    }
    const start = await page.evaluate(() => window.__held());
    expect(start).not.toBeNull();
    await expect(bar(page)).toBeVisible();
    // The end handle, two rows down.
    const box = await page
      .locator('[data-testid="terminal-selection-handle"][data-end="end"]')
      .boundingBox();
    if (!box) throw new Error("no end handle");
    const h = await page.evaluate(() => {
      const term = window.__term;
      const r = term.element
        ?.querySelector(".xterm-screen")
        ?.getBoundingClientRect();
      return (r?.height ?? 0) / term.rows;
    });
    const from = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    const to = { x: from.x, y: from.y + 2 * h };
    await send(page, "touchstart", from);
    for (let i = 1; i <= 6; i++) {
      await send(page, "touchmove", {
        x: from.x,
        y: from.y + ((to.y - from.y) * i) / 6,
      });
      await page.evaluate(
        () => new Promise<void>((done) => requestAnimationFrame(() => done())),
      );
    }
    await send(page, "touchend", to);
    const widened = await page.evaluate(() => window.__held());
    expect(widened?.start).toEqual(start?.start);
    expect(widened?.end.line).toBe((start?.end.line ?? 0) + 2);
    await picture(page, info, "replay-touch-select");
    // Output went on under the hold and the handle's drag.
    expect(await framesWritten(page)).toBeGreaterThanOrEqual(
      began + STREAMING_PER_S,
    );
    await pause(page);
    const expected = await heldText(page);
    expect(expected).toBeTruthy();
    await bar(page).getByRole("button", { name: "Copy" }).click();
    await expect.poll(written).toEqual([expected]);
    await resume(page);
    // Neither the hold, nor the handle, nor Copy reached the program.
    expect((await sent(page)).filter((d) => MOUSE_REPORT.test(d))).toEqual([]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
