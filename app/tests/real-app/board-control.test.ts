import { mkdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { workWrite } from "../e2e/work-writes";
import { WebDriver } from "./webdriver";

/**
 * BOARD CONTROL ON THE REAL DESKTOP APP: a card moved by key keeps focus, a
 * card dragged by AppKit's own mouse lands where it is let go, new activity
 * brings a dragged card back to the top (DL-616, DL-619), a pin from the
 * card's menu keeps it on top, and an archived card comes back from the
 * Archived lane. Every step is read back from the screen, and screenshots
 * are written to be read.
 *
 * Opt-in, as every test that opens a window is (`board.test.ts` says how):
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_DATA_DIR   the app's HYLLA_DATA_DIR
 *   HYLLA_REALAPP_CLI        the `hylla` binary that serves it
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
const CLI = process.env.HYLLA_REALAPP_CLI;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const declared =
  WEBDRIVER !== undefined && DATA !== undefined && CLI !== undefined;

const ORCH = "realapp-orchestrator";

describe.skipIf(!declared)("board control on the real desktop app", () => {
  let wd: WebDriver;
  const stamp = Date.now().toString(36);
  const column = `realapp-order-${stamp}`;
  const label = "Real app order";
  const keys: Record<string, string> = {};
  const ids: Record<string, string> = {};
  let reports = "";
  let n = 0;
  let timingStarted = false;

  async function shot(name: string): Promise<void> {
    if (!SHOTS) return;
    mkdirSync(SHOTS, { recursive: true });
    writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
  }

  /** The column's cards on screen, top first, by their letters. */
  async function order(): Promise<string> {
    const shown = await wd.run<string[]>(
      `return [...document.querySelectorAll('section[data-column="' + arguments[0] + '"] [data-board-card-id]')]
         .map((e) => e.getAttribute("data-board-card-id"));`,
      column,
    );
    const letter = new Map(Object.entries(ids).map(([k, v]) => [v, k]));
    return shown.map((id) => letter.get(id) ?? "?").join("");
  }

  /** What the board shows now, said when an order never comes. */
  async function boardNow(): Promise<string> {
    return JSON.stringify(
      await wd.run<unknown>(
        `return {
           page: document.querySelector("[data-board-page]") !== null,
           column: document.querySelector('section[data-column="' + arguments[0] + '"]') !== null,
           cards: [...document.querySelectorAll("[data-board-card-id]")].length,
           sidebars: [...document.querySelectorAll("aside[data-sidebar-group]")].map((a) => a.getAttribute("aria-label") + ":" + (a.getAttribute("data-folded") ?? "open")),
           error: document.querySelector('[data-testid="kanban-error"]')?.textContent ?? null,
         };`,
        column,
      ),
    );
  }

  async function untilOrder(want: string, what: string): Promise<void> {
    let seen = "";
    await wd
      .until(`${what}: ${want}`, async () => {
        seen = await order();
        return seen === want ? true : null;
      })
      .catch(async (e: unknown) => {
        throw new Error(
          `${e instanceof Error ? e.message : String(e)}; last seen “${seen}”, board ${await boardNow()}`,
        );
      });
  }

  /** Where card `k` is on screen, in CSS pixels, with the pixel ratio. */
  async function centre(k: string) {
    return wd.run<{ x: number; y: number; dpr: number }>(
      `const r = document.querySelector('[data-board-card-id="' + arguments[0] + '"]').getBoundingClientRect();
       return { x: r.left + r.width / 2, y: r.top + r.height / 2, dpr: window.devicePixelRatio };`,
      ids[k],
    );
  }

  /** One step of a drag by AppKit's own mouse. */
  async function mouse(
    phase: "down" | "drag" | "up",
    at: { x: number; y: number; dpr: number },
  ): Promise<void> {
    await wd.nativeInput(path.join(reports, `mouse-${n++}.json`), {
      kind: "left_mouse",
      phase,
      x: at.x,
      y: at.y,
      device_pixel_ratio: at.dpr,
    });
  }

  /**
   * A click by AppKit's own mouse on the first element `css` matches, whose
   * words are `words` when given. A menu opens on the press itself, which a
   * WebDriver click never sends.
   */
  async function clickWords(css: string, words?: string): Promise<void> {
    const at = await wd.until(`${css} “${words ?? ""}”`, () =>
      wd.run<{ x: number; y: number; dpr: number } | null>(
        `const e = [...document.querySelectorAll(arguments[0])]
           .find((e) => arguments[1] === null || (e.textContent ?? "").trim() === arguments[1]);
         if (!e) return null;
         const r = e.getBoundingClientRect();
         if (r.width === 0) return null;
         return { x: r.left + r.width / 2, y: r.top + r.height / 2, dpr: window.devicePixelRatio };`,
        css,
        words ?? null,
      ),
    );
    await wd.nativeClickAt(path.join(reports, `mouse-${n++}.json`), at);
  }

  async function notice(): Promise<string> {
    return wd.run<string>(
      `return document.querySelector('[data-testid="kanban-notice"]')?.textContent ?? "";`,
    );
  }

  /** axe-core, inside the real WKWebView, on what `selector` matches. */
  async function axe(selector: string): Promise<unknown[]> {
    const require = createRequire(import.meta.url);
    const source = (await import("node:fs")).readFileSync(
      require.resolve("axe-core/axe.min.js"),
      "utf8",
    );
    await wd.run(source);
    return wd.runAsync<unknown[]>(
      `const done = arguments[arguments.length - 1];
       window.axe.run(document.querySelector(arguments[0]), { runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"] })
         .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((x) => x.target) }))))
         .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
      selector,
    );
  }

  beforeAll(async () => {
    process.env.HYLLA_WORK_DB = path.join(DATA as string, "work.db");
    process.env.HYLLA_E2E_HYLLA_BIN = CLI;
    reports = path.join(path.dirname(DATA as string), "board-control-native");
    mkdirSync(reports, { recursive: true });
    wd = await WebDriver.open(WEBDRIVER as string);
    await wd.until("the IPC bridge in the page", async () =>
      (await wd.run<boolean>(
        "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
      ))
        ? true
        : null,
    );
    await wd.scriptTimeout(30_000);
    await wd.run(
      `const started = performance.now();
       const timing = { started, column: null, cards: null };
       window.__boardControlTiming = timing;
       const read = () => {
         const section = document.querySelector('section[data-column="' + arguments[0] + '"]');
         if (section && timing.column === null) timing.column = performance.now() - started;
         if (section?.querySelectorAll('[data-board-card-id]').length === 3 && timing.cards === null)
           timing.cards = performance.now() - started;
       };
       window.__boardControlObserver?.disconnect();
       window.__boardControlObserver = new MutationObserver(read);
       window.__boardControlObserver.observe(document.body, { childList: true, subtree: true });
       read();`,
      column,
    );
    timingStarted = true;
    // The person's own column, made as the app makes one.
    const added = await wd.invoke("hylla_board_column", {
      request: { op: "add", name: column, label },
    });
    expect("ok" in added, JSON.stringify(added)).toBe(true);
    await wd.run(
      `window.__boardControlTiming.columnWritten = performance.now() - window.__boardControlTiming.started;`,
    );
    for (const k of ["a", "b", "c"]) {
      keys[k] = `realapp-${k}-${stamp}`;
      const card = workWrite("hylla_card_create", {
        card_id: keys[k],
        author: ORCH,
        column,
        title: `Order ${k.toUpperCase()}`,
        body: "Made by the real-app board-control test.",
      }) as { node_id: string };
      ids[k] = card.node_id;
    }
    await wd.run(
      `window.__boardControlTiming.cardsWritten = performance.now() - window.__boardControlTiming.started;`,
    );
    if (!(await wd.find("[data-board-page]"))) {
      const tab = await wd.hyllaTab("Board");
      // An unfolded Hylla sidebar shows the view last chosen in it, and its
      // rail says which by aria-pressed; a press on the tab already showing
      // would fold the sidebar again.
      const showing = await wd.run<string | null>(
        `return document.querySelector("[data-realapp-hylla-tab]")?.getAttribute("aria-pressed") ?? null;`,
      );
      if (showing !== "true") await wd.click(tab);
    }
    await wd.until("the board in the page", () => wd.find("[data-board-page]"));
    await wd.run(
      `window.__boardControlTiming.boardNavigated = performance.now() - window.__boardControlTiming.started;`,
    );
    // A menu or a card an earlier run left open is closed, as a person would.
    await wd.press("");
    for (let i = 0; i < 6; i++) {
      const back = await wd.find('[data-testid="kanban-card-back"]');
      if (back === null) break;
      await wd.click(back);
    }
    await wd.run(
      `document.querySelector('section[data-column="' + arguments[0] + '"]')?.scrollIntoView({ inline: "start", block: "nearest" }); return true;`,
      column,
    );
  }, 120_000);

  afterAll(async () => {
    try {
      if (timingStarted) {
        const timing = await wd.run<unknown>(
          `window.__boardControlObserver?.disconnect();
           return { ...window.__boardControlTiming, elapsed: performance.now() - window.__boardControlTiming.started };`,
        );
        console.log("board-control readiness:", JSON.stringify(timing));
        if (SHOTS) {
          mkdirSync(SHOTS, { recursive: true });
          writeFileSync(
            path.join(SHOTS, "board-control-readiness.json"),
            JSON.stringify(timing, null, 2),
          );
        }
      }
    } catch {
      // Diagnostics must not replace the setup or readiness failure.
      console.warn("board-control readiness capture failed");
    } finally {
      await wd?.close();
    }
  });

  it("new cards start on top, newest first", async () => {
    await untilOrder("cba", "newest first");
    await shot("board-control-1-new");
  }, 60_000);

  // The app's WebDriver sends each key of a chord as its own page event and
  // drops the modifier (a probe read `altKey: false` on the arrow), and
  // AppKit input here takes no modifier, so Alt+Down is dispatched in the
  // page: the board's own handler runs in WKWebView, but the event is not
  // the OS's. Real keys are driven in Chromium by
  // `tests/e2e/board-activity-order.spec.ts`.
  it("Alt and the down arrow moves the focused card, which keeps focus", async () => {
    await wd.run(
      `const card = document.querySelector('[data-board-card-id="' + arguments[0] + '"]');
       card.focus();
       card.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", altKey: true, bubbles: true, cancelable: true }));
       return document.activeElement === card;`,
      ids.c,
    );
    await untilOrder("bca", "moved down by key");
    expect(
      await wd.run<string | null>(
        "return document.activeElement?.getAttribute('data-board-card-id') ?? null;",
      ),
    ).toBe(ids.c);
    await untilNotice("Moved “Order C” to place 2 in Real app order.");
    await shot("board-control-2-key");
  }, 60_000);

  /** The lines card `k`'s history holds for a move within its column. */
  async function movedLines(k: string): Promise<string[]> {
    const read = await wd.invoke("hylla_kanban_board");
    if (!("ok" in read)) throw new Error(JSON.stringify(read));
    type Card = {
      id: string;
      history?: { body: string; change?: { action: string } | null }[];
    };
    const card = (read.ok as { free_cards: Card[] }).free_cards.find(
      (c) => c.id === ids[k],
    );
    return (card?.history ?? [])
      .filter((c) => c.change?.action === "reordered")
      .map((c) => c.body);
  }

  async function untilNotice(want: string): Promise<void> {
    await wd.until(`the notice “${want}”`, async () =>
      (await notice()) === want ? true : null,
    );
  }

  // Found by the check: forty quick presses while a move was on its way made
  // no net move; then each press wrote its own line in the card's thread.
  // From B C A: twenty Ups take C to the top and find no way on; ten Downs
  // and ten Ups bring it back there. Every press counts, and the run is ONE
  // move and ONE line, for where it ends.
  it("forty quick presses are one move and one line, to where they end", async () => {
    const before = await movedLines("c");
    await wd.run(
      `const card = document.querySelector('[data-board-card-id="' + arguments[0] + '"]');
       card.focus();
       const keys = [
         ...Array(20).fill("ArrowUp"),
         ...Array(10).fill("ArrowDown"),
         ...Array(10).fill("ArrowUp"),
       ];
       for (const key of keys) {
         card.dispatchEvent(new KeyboardEvent("keydown", { key, altKey: true, bubbles: true, cancelable: true }));
       }
       return true;`,
      ids.c,
    );
    await untilNotice("Moved “Order C” to place 1 in Real app order.");
    await untilOrder("cba", "the run's one move");
    await wd.until("one more line in C's thread", async () =>
      (await movedLines("c")).length > before.length ? true : null,
    );
    // An absence, which no event shows: the mover holds no signal that it is
    // idle. A second write would go the moment the first settles, or after
    // one more key rest (`KEYS_REST_MS` in `useCardMover.ts`); this wait is
    // two of those rests, to cover either with the write's own time, and
    // must grow if `KEYS_REST_MS` does.
    await new Promise((r) => setTimeout(r, 600));
    const after = await movedLines("c");
    expect(after.slice(before.length)).toEqual([
      "Moved to place 1 in Real app order.",
    ]);
    expect(
      await wd.run<string | null>(
        "return document.activeElement?.getAttribute('data-board-card-id') ?? null;",
      ),
    ).toBe(ids.c);
    await shot("board-control-2b-forty-presses");
    // The card's own thread, on screen: the run's one line.
    await wd.click(
      await wd.until("card C", () =>
        wd.find(`[data-board-card-id="${ids.c}"]`),
      ),
    );
    const detail = '[data-testid="kanban-card-detail"]';
    await wd.until("C's thread", async () =>
      (await wd.run<number>(
        `const d = document.querySelector(arguments[0]);
         return d ? (d.textContent.match(/Moved to place 1 in Real app order\\./g) ?? []).length : -1;`,
        detail,
      )) === 1
        ? true
        : null,
    );
    await wd.run(
      `[...document.querySelectorAll(arguments[0] + " *")].reverse()
         .find((e) => e.children.length === 0 && e.textContent.includes("Moved to place 1"))
         ?.scrollIntoView({ block: "center" });
       return true;`,
      detail,
    );
    await shot("board-control-2c-forty-presses-thread");
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
    await untilOrder("cba", "back on the board");
  }, 90_000);

  it("a card dragged by the mouse lands where it is let go", async () => {
    const from = await centre("b");
    const below = await centre("a");
    await mouse("down", from);
    const to = { ...below, y: below.y + 40 };
    for (let i = 1; i <= 8; i++) {
      await mouse("drag", {
        x: from.x + ((to.x - from.x) * i) / 8,
        y: from.y + ((to.y - from.y) * i) / 8,
        dpr: from.dpr,
      });
    }
    await shot("board-control-3-dragging");
    // The lifted card stays inside the board, never over the editor beside it.
    const inside = await wd.run<{ ghost: DOMRect; board: DOMRect } | null>(
      `const g = document.querySelector("[data-drag-ghost]");
       const b = document.querySelector("[data-board-page]");
       return g && b ? { ghost: g.getBoundingClientRect().toJSON(), board: b.getBoundingClientRect().toJSON() } : null;`,
    );
    expect(inside, "the ghost and the board are drawn").not.toBeNull();
    if (inside !== null) {
      expect(inside.ghost.left).toBeGreaterThanOrEqual(inside.board.left);
      expect(inside.ghost.right).toBeLessThanOrEqual(inside.board.right);
    }
    await mouse("up", to);
    await untilOrder("cab", "dropped below A");
    await shot("board-control-4-dropped");
  }, 60_000);

  it("new activity brings a dragged card back to the top", async () => {
    workWrite("hylla_card_comment", {
      card_key: keys.b,
      author: ORCH,
      body: "Something new on B.",
      to: ["developer"],
    });
    await untilOrder("bca", "activity tops B");
    await shot("board-control-5-activity");
  }, 60_000);

  /**
   * The menu opens on the press. WebDriver's click is the element's own
   * `click()`, with no press, so it leaves the menu shut: the control that
   * shows `nativeClick` is what opens it.
   */
  it("the card's menu stays shut on WebDriver's click and opens on AppKit's", async () => {
    // Opened by AppKit's own click, a press as a person's is. For 700 ms
    // after a drag the board takes a click with no press before it as the
    // drag's own (`CLICK_AFTER_DRAG_MS` in `useCardMover.ts`), and this test
    // starts within that time of the drag two tests back, so WebDriver's
    // press-less click was eaten. Card
    // board-click-after-drag-eats-keyboard-activation-2026-11-09.
    await wd.nativeClick(
      path.join(reports, `mouse-${n++}.json`),
      await wd.until("card A", () =>
        wd.find(`[data-board-card-id="${ids.a}"]`),
      ),
    );
    const trigger = await wd.until("Card actions", () =>
      wd.find(
        '[data-testid="kanban-card-detail"] button[aria-label="Card actions"]',
      ),
    );
    // Open and done fading in, so the screenshot shows the menu as it rests.
    const menuOpen = () =>
      wd.run<boolean>(
        `const m = document.querySelector('[role="menu"][data-state="open"]');
         return m !== null && m.getAnimations({ subtree: true }).every((a) => a.playState === "finished");`,
      );
    await wd.click(trigger);
    // A menu the click opened is in the page, open, once React has drawn what
    // the click did: two frames on. Asked of the menu at all, fading or not,
    // so a menu still fading in is never read as shut.
    expect(
      await wd.runAsync<boolean>(
        `const done = arguments[arguments.length - 1];
         requestAnimationFrame(() => requestAnimationFrame(() =>
           done(document.querySelector('[role="menu"][data-state="open"]') !== null)));`,
      ),
    ).toBe(false);
    await wd.nativeClick(path.join(reports, `mouse-${n++}.json`), trigger);
    await wd.until("the menu open", async () =>
      (await menuOpen()) ? true : null,
    );
    await shot("board-control-5b-menu-open-native");
    await wd.press("");
    await wd.until("the menu shut", async () =>
      (await menuOpen()) ? null : true,
    );
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
  }, 60_000);

  it("Pin from the card's menu keeps it on top, marked", async () => {
    await wd.click(
      await wd.until("card A", () =>
        wd.find(`[data-board-card-id="${ids.a}"]`),
      ),
    );
    await clickWords(
      '[data-testid="kanban-card-detail"] button[aria-label="Card actions"]',
    );
    await clickWords('[role="menuitem"]', "Pin to top");
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
    await untilOrder("abc", "pinned A on top");
    expect(
      await wd.run<boolean>(
        `return document.querySelector('[data-board-card-id="' + arguments[0] + '"]')?.hasAttribute("data-pinned") ?? false;`,
        ids.a,
      ),
    ).toBe(true);
    // Activity on another card never lifts it above the pin.
    workWrite("hylla_card_comment", {
      card_key: keys.c,
      author: ORCH,
      body: "Something new on C.",
      to: ["developer"],
    });
    await untilOrder("acb", "C tops the unpinned, under the pin");
    await shot("board-control-6-pinned");
  }, 60_000);

  it("an archived card comes back from the Archived lane", async () => {
    await wd.click(
      await wd.until("card B", () =>
        wd.find(`[data-board-card-id="${ids.b}"]`),
      ),
    );
    await clickWords(
      '[data-testid="kanban-card-detail"] button[aria-label="Card actions"]',
    );
    await clickWords('[role="menuitem"]', "Archive…");
    await clickWords('[role="alertdialog"] button', "Archive card");
    await untilOrder("ac", "B archived");
    const lane = await wd.invoke("hylla_board_archived_lane", {
      request: { shown: true },
    });
    expect("ok" in lane, JSON.stringify(lane)).toBe(true);
    await wd.until("the Archived lane", () => wd.find("[data-archived-lane]"));
    await wd.run(
      `document.querySelector("[data-archived-lane]").scrollIntoView({ inline: "end", block: "nearest" }); return true;`,
    );
    await shot("board-control-7-archived");
    expect(await axe("[data-testid='kanban-board']")).toEqual([]);
    await clickWords("[data-archived-lane] button", "Restore");
    await wd.run(
      `document.querySelector('section[data-column="' + arguments[0] + '"]')?.scrollIntoView({ inline: "start", block: "nearest" }); return true;`,
      column,
    );
    // A restore is activity: B comes back on top of the unpinned cards.
    await untilOrder("abc", "B restored, on top under the pin");
    expect(await notice()).toBe("Restored “Order B”.");
    await shot("board-control-8-restored");
    await wd.invoke("hylla_board_archived_lane", { request: { shown: false } });
  }, 90_000);
});
