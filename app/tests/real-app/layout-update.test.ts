import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { OPEN_PALETTE, WebDriver } from "./webdriver";

/**
 * EVERY LAYOUT CHOICE SURVIVES AN APP UPDATE (DL-615 item 1), on the REAL
 * desktop app: the sidebar widths, a terminal split and the board's width
 * beside the tabs, set by the person on one build, open unchanged on the
 * next build over the same data dir.
 *
 * Two runs, one per build, on one data dir:
 *
 *   HYLLA_REALAPP_LAYOUT_PHASE=set    on the build before the update: sets
 *                                      each size with the keys a person
 *                                      uses, and writes what it measured
 *   HYLLA_REALAPP_LAYOUT_PHASE=check  on the build after it, the app
 *                                      relaunched: every size is as set
 *
 *   HYLLA_REALAPP_WEBDRIVER    the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_LAYOUT_FILE  where `set` writes what it measured
 *   HYLLA_REALAPP_SHOTS        where screenshots go (optional; read them)
 *
 * Opt-in, as every test that opens a window is; without them it reports
 * SKIP. Quit the app between the runs: the update is a relaunch.
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const PHASE = process.env.HYLLA_REALAPP_LAYOUT_PHASE;
const FILE = process.env.HYLLA_REALAPP_LAYOUT_FILE;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const declared =
  WEBDRIVER !== undefined &&
  FILE !== undefined &&
  (PHASE === "set" || PHASE === "check");

/** A window wide enough for both sidebars, the tabs and the board beside them. */
const WINDOW = { width: 1600, height: 1000 };
const ENTER = "";
const LEFT = "";
const RIGHT = "";

/** What one build measured: every size the person set, px. */
type Layout = {
  workspace: number;
  hylla: number | null;
  board: number;
  /** Each pane of the split, left to right. */
  panes: number[];
};

/** The sizes on screen, read from the drawn boxes. */
const MEASURE = `
  const w = (el) => (el ? Math.round(el.getBoundingClientRect().width) : null);
  const aside = (name) => document.querySelector('aside[aria-label="' + name + '"]');
  const board = document.querySelector('[data-main-view="board"]');
  const leaves = [...document.querySelectorAll("[data-pane-leaf]")]
    .filter((el) => el.getClientRects().length > 0);
  return {
    workspace: w(aside("Workspace")),
    hylla: w(aside("Hylla")),
    board: w(board),
    panes: leaves.map((el) => w(el)),
  };`;

describe.skipIf(!declared)("the layout through an app update", () => {
  async function shot(wd: WebDriver, name: string): Promise<void> {
    if (!SHOTS) return;
    mkdirSync(SHOTS, { recursive: true });
    writeFileSync(
      path.join(SHOTS, `layout-update-${PHASE}-${name}.png`),
      await wd.screenshot(),
    );
  }

  /** Two frames: the group lays out, then React draws what it reported. */
  const settle = (wd: WebDriver) =>
    wd.runAsync(
      `const done = arguments[arguments.length - 1];
       requestAnimationFrame(() => requestAnimationFrame(() => done(null)));`,
    );

  /** Marks the element `script` returns, and gives its WebDriver reference. */
  async function mark(
    wd: WebDriver,
    what: string,
    script: string,
  ): Promise<string> {
    return wd.until(what, async () =>
      (await wd.run<boolean>(
        `document.querySelectorAll("[data-realapp-mark]").forEach((e) => e.removeAttribute("data-realapp-mark"));
         const el = (() => { ${script} })();
         el?.setAttribute("data-realapp-mark", "");
         return el != null;`,
      ))
        ? wd.find("[data-realapp-mark]")
        : null,
    );
  }

  /** The handle beside `panelScript`'s panel, focused, pressed `n` times. */
  async function press(
    wd: WebDriver,
    what: string,
    handleScript: string,
    key: string,
    n: number,
  ): Promise<void> {
    await mark(wd, what, handleScript);
    await wd.run(
      `document.querySelector("[data-realapp-mark]").focus();
       return document.activeElement?.hasAttribute("data-realapp-mark");`,
    );
    for (let i = 0; i < n; i++) {
      await wd.press(key);
      await settle(wd);
    }
  }

  async function palette(wd: WebDriver, command: string): Promise<void> {
    if ((await wd.find(OPEN_PALETTE)) === null)
      await wd.click(
        await mark(
          wd,
          "the palette button",
          `return [...document.querySelectorAll("button")].find((b) =>
             (b.getAttribute("aria-label") || b.title || b.textContent.trim()) === "Command palette");`,
        ),
      );
    const box = await wd.until("the palette", () => wd.find(OPEN_PALETTE));
    await wd.clear(box);
    await wd.type(box, command);
    await wd.until(`"${command}" offered`, async () =>
      (await wd.run<boolean>(
        `return [...document.querySelectorAll('[role="option"]')]
           .some((o) => (o.textContent ?? "").includes(arguments[0]));`,
        command,
      ))
        ? true
        : null,
    );
    await wd.press(ENTER);
  }

  async function drawn(wd: WebDriver): Promise<void> {
    await wd.until("the sidebars drawn", async () =>
      (await wd.run<boolean>(
        `return document.querySelector('aside[aria-label="Workspace"]') !== null;`,
      ))
        ? true
        : null,
    );
    await wd.setSize(WINDOW.width, WINDOW.height);
    await settle(wd);
  }

  it.runIf(PHASE === "set")(
    "sets each size as a person does, on the build before the update",
    async () => {
      const wd = await WebDriver.open(WEBDRIVER as string);
      try {
        await drawn(wd);
        await shot(wd, "0-launch");

        // A terminal, split in two.
        await palette(wd, "New terminal");
        await wd.until("a terminal", async () =>
          (await wd.run<number>(
            `return document.querySelectorAll("[data-pane-leaf]").length;`,
          )) > 0
            ? true
            : null,
        );
        await palette(wd, "Split pane right");
        await wd.until("the split", async () =>
          ((await wd.run(MEASURE)) as Layout).panes.length === 2 ? true : null,
        );

        // The board beside the tabs.
        await wd.click(await wd.hyllaTab("Board"));
        await wd.click(
          await mark(
            wd,
            "Expand board",
            `return document.querySelector('aside [data-feature-surface="kanban"] button[aria-label="Expand board"]')
               ?? [...document.querySelectorAll('aside [data-feature-surface="kanban"] button')].find((b) => b.textContent.trim() === "Expand");`,
          ),
        );
        await wd.until("the board beside the tabs", async () =>
          (await wd.find('[data-main-view="board"]')) ? true : null,
        );
        // The Hylla sidebar open again, showing the graph, to size it too.
        await wd.click(await wd.hyllaTab("Graph"));
        await settle(wd);
        await shot(wd, "1-before-sizing");

        await press(
          wd,
          "the Workspace sidebar's handle",
          `return document.querySelector('aside[aria-label="Workspace"]')
             ?.closest("[data-panel]")?.nextElementSibling;`,
          RIGHT,
          3,
        );
        await press(
          wd,
          "the Hylla sidebar's handle",
          `return document.querySelector('aside[aria-label="Hylla"]')
             ?.closest("[data-panel]")?.previousElementSibling;`,
          LEFT,
          2,
        );
        await press(
          wd,
          "the board's handle",
          `return document.querySelector('[data-main-view="board"]')
             ?.closest("[data-panel]")?.previousElementSibling;`,
          LEFT,
          2,
        );
        await press(
          wd,
          "the split's handle",
          `const leaf = document.querySelector("[data-pane-leaf]");
           return leaf?.closest("[data-panel]")?.nextElementSibling;`,
          LEFT,
          3,
        );
        const set = (await wd.run(MEASURE)) as Layout;
        await shot(wd, "2-set");
        // What this build saved, once its quiet periods have passed: the
        // layout row and the tabs, each in its settings.db row.
        const saved = await wd.until(
          "the split saved",
          async () => {
            const rows = await wd.invoke("hylla_app_store_entries", {
              store: "spaces",
            });
            const row = await wd.invoke("hylla_ui_layout_get");
            if (!("ok" in rows) || !("ok" in row)) return null;
            const found = JSON.stringify(rows.ok).includes('"sizes"');
            return found ? { row: row.ok, spaces: rows.ok } : null;
          },
          20_000,
        );
        writeFileSync(
          FILE as string,
          JSON.stringify({ set, ...saved, window: await wd.size() }, null, 2),
        );
        expect(set.panes).toHaveLength(2);
        expect(set.board).toBeGreaterThan(0);
      } finally {
        await wd.close();
      }
    },
    240_000,
  );

  it.runIf(PHASE === "check")(
    "opens every size as it was set, on the build after the update",
    async () => {
      const before = JSON.parse(readFileSync(FILE as string, "utf8")) as {
        set: Layout;
        row: { sizes: Record<string, number> };
        spaces: [string, unknown][];
      };
      // The update must open what the earlier build kept: its saved row,
      // which is what any later build has to go on.
      const split = JSON.stringify(before.spaces).match(
        /"sizes":\[([0-9.]+),([0-9.]+)\]/,
      );
      if (split === null) throw new Error("the earlier build saved no split");
      const kept = {
        workspace: before.row.sizes.primary,
        hylla: before.row.sizes.secondary,
        board: before.row.sizes["main-board"],
        firstPaneShare: Number(split[1]),
      };
      const wd = await WebDriver.open(WEBDRIVER as string);
      try {
        await drawn(wd);
        // A restored tab is drawn once shown: the terminal tab, the split's.
        await wd.until("the restored split", async () => {
          const m = (await wd.run(MEASURE)) as Layout;
          return m.panes.length === 2 && m.board !== null ? true : null;
        });
        await new Promise((r) => setTimeout(r, 1000));
        await settle(wd);
        const now = (await wd.run(MEASURE)) as Layout;
        await shot(wd, "after-update");
        const [a, b] = now.panes;
        const opened = {
          workspace: now.workspace,
          hylla: now.hylla,
          board: now.board,
          firstPaneShare: (a / (a + b)) * 100,
        };
        writeFileSync(
          `${FILE}.after.json`,
          JSON.stringify(
            { drawnBefore: before.set, kept, opened, drawnAfter: now },
            null,
            2,
          ),
        );
        // Within one pixel, or one percent of the split: what rounding to
        // whole pixels can move.
        expect(opened.workspace).toBeCloseTo(kept.workspace, -0.4);
        expect(opened.hylla).toBeCloseTo(kept.hylla, -0.4);
        expect(opened.board).toBeCloseTo(kept.board, -0.4);
        expect(opened.firstPaneShare).toBeCloseTo(kept.firstPaneShare, -0.4);
      } finally {
        await wd.close();
      }
    },
    240_000,
  );
});
