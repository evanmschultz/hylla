import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

/**
 * A NARROW WINDOW KEEPS THE BOARD (card 43ae0a89). The Hylla sidebar holds the
 * board; folded to its edge, the board is gone. A window too narrow for both
 * sidebars folds the Workspace one, the first in screen order
 * (`planWindowFolds`), and gives it back once the window is wide again
 * (`giveBack`).
 *
 * The defect: a window narrowed in the moment after a give-back, before the
 * page has drawn what the give-back changed, folded the Hylla sidebar
 * instead, and nothing opened it again until the window grew. The compose
 * spec met it about one run in five: each test ends at 800x600, the next
 * starts at 420x280 a few ms later, and a loaded machine stretches that
 * moment.
 *
 * Here the moment is held open on purpose, so the test is not left to the
 * machine's load: the page is kept busy for a while right after the
 * give-back is drawn, and the window is narrowed during that time, as a slow
 * frame on a loaded machine does.
 *
 * Opt-in, as every test that opens a window is (`board.test.ts`):
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_SHOTS      where screenshots and notes go (optional)
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

/** Rounds of widen-then-narrow; each must keep the board. */
const ROUNDS = 5;
/**
 * How long the page is kept busy after the give-back, ms: far longer than a
 * window resize takes, so the narrowing lands inside it on any machine.
 */
const BUSY_MS = 1500;
/** When the window is narrowed after it was widened, ms: inside BUSY_MS. */
const NARROW_AFTER_MS = 300;

/** The two sidebars and the board, as drawn now. */
type Seen = {
  innerWidth: number;
  workspace: number;
  hylla: number;
  hyllaFolded: boolean;
  board: boolean;
};

const SEEN = `const w = document.getElementById("sidebar-primary");
  const h = document.getElementById("sidebar-secondary");
  return {
    innerWidth: window.innerWidth,
    workspace: w ? w.offsetWidth : -1,
    hylla: h ? h.offsetWidth : -1,
    hyllaFolded: document.querySelector('aside[data-sidebar-group="Hylla"][data-folded="true"]') !== null,
    board: document.querySelector("[data-board-page]") !== null,
  };`;

/**
 * Keeps the page busy for `busy` ms the first time the Workspace sidebar is
 * drawn open again: in the frame of the give-back, before the page has
 * handled the size the give-back drew. Records when, by the wall clock, so
 * the test can show its narrowing landed inside.
 */
const HOLD = `const busy = arguments[0];
  const panel = document.getElementById("sidebar-primary");
  const grow = () => Number.parseFloat(panel.style.flexGrow || "0");
  window.__narrowHold = { armed: grow(), start: null, end: null };
  const watch = new MutationObserver(() => {
    if (grow() <= 0) return;
    watch.disconnect();
    window.__narrowHold.start = Date.now();
    window.__narrowHold.innerWidth = window.innerWidth;
    while (Date.now() - window.__narrowHold.start < busy) {}
    window.__narrowHold.end = Date.now();
  });
  watch.observe(panel, { attributes: true, attributeFilter: ["style"] });
  return window.__narrowHold.armed;`;

describe.skipIf(WEBDRIVER === undefined)(
  "a narrow window keeps the board in the real desktop app",
  () => {
    let wd: WebDriver;
    const notes: unknown[] = [];

    const seen = () => wd.run<Seen>(SEEN);

    /** Waits for the sidebars to hold still: the same two frames apart. */
    async function settled(): Promise<Seen> {
      const frame = () =>
        wd.runAsync<string>(
          `const done = arguments[arguments.length - 1];
           requestAnimationFrame(() => requestAnimationFrame(() => {
             const w = document.getElementById("sidebar-primary");
             const h = document.getElementById("sidebar-secondary");
             done([window.innerWidth, w?.offsetWidth, h?.offsetWidth].join("/"));
           }));`,
        );
      let was = await frame();
      await wd.until("the sidebars settled", async () => {
        const now = await frame();
        const same = now === was;
        was = now;
        return same ? true : null;
      });
      return seen();
    }

    /** At 800x600, both sidebars open and the board showing. */
    async function wide(): Promise<Seen> {
      await wd.setSize(800, 600);
      return wd.until("both sidebars open at 800x600", async () => {
        const now = await seen();
        return now.innerWidth === 800 &&
          now.workspace >= 200 &&
          now.hylla >= 200 &&
          now.board
          ? now
          : null;
      });
    }

    beforeAll(async () => {
      wd = await WebDriver.open(WEBDRIVER as string);
      await wd.until("the IPC bridge in the page", async () =>
        (await wd.run<boolean>(
          "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
        ))
          ? true
          : null,
      );
      await wd.setSize(800, 600);
      // The board, where it lives: the Hylla sidebar's Board tab.
      if (!(await wd.find("[data-board-page]"))) {
        await wd.click(await wd.hyllaTab("Board"));
        await wd.until("the board", () => wd.find("[data-board-page]"));
      }
      // The Workspace sidebar open, as the person leaves it: a fold the
      // window forced is given back only to a sidebar the person left open.
      if ((await seen()).workspace < 200)
        await wd.click(
          await wd.until("the sidebar toggle", () =>
            wd.find('button[aria-label="Toggle sidebar"]'),
          ),
        );
      await wide();
    }, 60_000);

    afterAll(async () => {
      if (SHOTS) {
        mkdirSync(SHOTS, { recursive: true });
        writeFileSync(
          path.join(SHOTS, "narrow-board.json"),
          JSON.stringify(notes, null, 2),
        );
      }
      if (wd) await wide().catch(() => undefined);
      await wd?.close();
    });

    it("narrowed while the page is busy just after a wider window gave the Workspace sidebar back, the Hylla sidebar stays open and shows the board", async () => {
      for (let round = 1; round <= ROUNDS; round += 1) {
        // Narrow: the window folds the Workspace sidebar, never Hylla's.
        await wd.setSize(420, 280);
        const narrow = await wd.until(
          "the Workspace sidebar folded",
          async () => {
            const now = await settled();
            return now.innerWidth === 420 && now.workspace <= 1 ? now : null;
          },
        );
        expect(narrow.hyllaFolded, JSON.stringify(narrow)).toBe(false);
        expect(narrow.board, JSON.stringify(narrow)).toBe(true);

        // Wide again, the Workspace sidebar given back, and narrowed while
        // the page is still busy from drawing that.
        const armed = await wd.run<number>(HOLD, BUSY_MS);
        await wd.setSize(800, 600);
        await new Promise((r) => setTimeout(r, NARROW_AFTER_MS));
        const narrowedAt = Date.now();
        await wd.setSize(420, 280);
        const hold = await wd.until("the busy moment over", () =>
          wd.run<{
            start: number | null;
            end: number | null;
            innerWidth?: number;
          } | null>(
            "return window.__narrowHold?.end != null ? window.__narrowHold : null;",
          ),
        );
        const after = await settled();
        notes.push({ round, armed, narrowedAt, hold, narrow, after });
        // The moment this test is about happened: the give-back was drawn
        // at 800 wide, and the window narrowed while the page was busy.
        expect(armed, "the Workspace sidebar folded when armed").toBe(0);
        expect(hold.innerWidth, JSON.stringify(hold)).toBe(800);
        expect(
          (hold.start ?? Number.POSITIVE_INFINITY) <= narrowedAt &&
            narrowedAt < (hold.end ?? 0),
          `narrowed inside the busy moment: ${JSON.stringify({ narrowedAt, hold })}`,
        ).toBe(true);
        expect(after.innerWidth).toBe(420);
        // The Hylla sidebar open, at its least or more, and the board in it.
        expect(
          after.hyllaFolded,
          `round ${round}: ${JSON.stringify(after)}`,
        ).toBe(false);
        expect(
          after.hylla,
          `round ${round}: ${JSON.stringify(after)}`,
        ).toBeGreaterThanOrEqual(200);
        expect(after.board, `round ${round}: ${JSON.stringify(after)}`).toBe(
          true,
        );

        await wide();
      }
    }, 300_000);
  },
);
