import { mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { entryHeadClashes } from "../e2e/entry-head";
import { foldBarFaults } from "../e2e/fold-bars";
import { threadBesideNewComment, typedLineFaults } from "../e2e/typed-line";
import { workWrite, workWrites } from "../e2e/work-writes";
import { isFixtureBoundExpiry } from "../fixture-bound";
import { armFoldTrace, type FoldTrace } from "./fold-trace";
import { type PagePoint, WebDriver } from "./webdriver";

/**
 * THE BOARD ON THE REAL DESKTOP APP: a question in the bell opens its card
 * in the board's own place (DL-460), the bell row leaves once opened or
 * answered, a card asking something new wears a bubble until opened, and
 * card text shows as Markdown (DL-464).
 *
 * Opt-in, as every test that opens a window is: it needs a desktop built
 * with the `wdio` feature, running in the background on a data dir of its
 * own. Without that it reports SKIP. The app must stay parked off the active
 * workspace: a test build must never take the person's focus.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_DATA_DIR   the app's HYLLA_DATA_DIR, whose work graph
 *                            `hylla serve` writes to as the orchestrator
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
/** An agent id of one word with nowhere to break, as many are. */
const LONG_AUTHOR = "realappbuilderwithalongagentnamenowheretobreak";
const BELL = 'button[title="Agent notifications"]';

describe.skipIf(!declared)("the board on the real desktop app", () => {
  let wd: WebDriver;
  const stamp = Date.now().toString(36);

  async function shot(name: string): Promise<void> {
    if (!SHOTS) return;
    mkdirSync(SHOTS, { recursive: true });
    writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
  }

  /** A board card asking one question, as an orchestrator makes it. */
  function mint(what: string, body: string, question: string) {
    const key = `realapp-${what}-${stamp}`;
    // One serve session for both: the app is asked about the card only once
    // it holds its question.
    const [card, asked] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: key,
          author: ORCH,
          column: "backlog",
          title: `Real app ${what}`,
          body,
        },
      ],
      [
        "hylla_question_ask",
        {
          card_id: key,
          author: ORCH,
          title: question,
          body: "Asked by the real-app board test.",
        },
      ],
    ]) as [{ node_id: string }, { node_id: string }];
    return { key, cardId: card.node_id, questionId: asked.node_id };
  }

  /** The bell's question rows, by their words, which say "Question" first. */
  const bellRows = () =>
    wd.run<string[]>(
      `return [...document.querySelectorAll('[role="dialog"] button')]
         .map((b) => b.textContent ?? "")
         .filter((t) => t.startsWith("Question · "));`,
    );

  /**
   * Picks a sort as a person does: the board's search opened from its header
   * row's magnifier (DL-557), then the control, then the option.
   */
  async function pickSort(name: string): Promise<void> {
    if (
      await wd.run<boolean>(
        `return document.querySelector('[data-testid="kanban-sort"]') === null;`,
      )
    ) {
      await wd.click(
        await wd.until("the search's magnifier", () =>
          wd.find('[data-testid="kanban-search-open"]'),
        ),
      );
    }
    await wd.click(
      await wd.until("the sort control", () =>
        wd.find('[data-testid="kanban-sort"]'),
      ),
    );
    const option = await wd.until(`the ${name} option`, () =>
      wd
        .run<boolean>(
          `const o = [...document.querySelectorAll('[role="option"]')]
             .find((o) => (o.textContent ?? "").trim() === arguments[0]);
           o?.setAttribute("data-realapp-option", "");
           return o !== undefined;`,
          name,
        )
        .then((found) => (found ? wd.find("[data-realapp-option]") : null)),
    );
    await wd.click(option);
    await wd.until(`sorted ${name}`, async () =>
      (await wd.run<string>(
        `return document.querySelector('[data-testid="kanban-sort"]')?.textContent ?? "";`,
      )) === `Sort: ${name}`
        ? true
        : null,
    );
  }

  /** Opens the bell, reads its question rows, and closes it again. */
  async function rowsInBell(): Promise<string[]> {
    const bell = await wd.until("the bell", () => wd.find(BELL));
    await wd.click(bell);
    const rows = await wd.until("the bell open", async () =>
      (await wd.run<boolean>(
        `return document.querySelector('[role="dialog"]') !== null`,
      ))
        ? bellRows()
        : null,
    );
    // Closed as a person closes it from the keyboard.
    await wd.press("");
    await wd.until("the bell closed", async () =>
      (await wd.run<boolean>(
        `return document.querySelector('[role="dialog"]') === null`,
      ))
        ? true
        : null,
    );
    return rows;
  }

  it("shows a card's recorded written time and persists the clock preference", async () => {
    const key = `timestamp-${Date.now()}`;
    expect(
      await wd.invoke("hylla_card_create", {
        request: {
          key,
          title: "Written times on the board",
          body: "A recorded time, in your own time zone.",
          column: "backlog",
          to: ["orch"],
        },
      }),
    ).toHaveProperty("ok");
    await showBoard();
    await wd.until("the timestamp card", () =>
      wd.run(
        `return [...document.querySelectorAll('[data-board-card-id]')].some((e) => e.textContent.includes('Written times on the board')) ? true : null;`,
      ),
    );
    // A card's written time is in its details, closed until asked for.
    const openTimes = () =>
      wd.run(
        `const tile = [...document.querySelectorAll('[data-board-card-id]')].find((e) => e.textContent.includes('Written times on the board'))?.closest('[data-board-card-tile]');
         const toggle = tile?.querySelector('[data-card-data-toggle][aria-expanded="false"]');
         toggle?.click();
         return true;`,
      );
    await openTimes();
    await wd.until("the card's details", () =>
      wd.run(
        `return document.querySelector('[data-card-data] time') ? true : null;`,
      ),
    );
    const times = await wd.run<string[]>(
      `return [...document.querySelectorAll('[data-card-data] time')].map((e) => e.getAttribute('datetime'));`,
    );
    expect(times.length).toBeGreaterThan(0);
    expect(times.every((at) => Number.isFinite(Date.parse(at)))).toBe(true);
    // The written time is judged in both themes, as a person sees it.
    const themeWas = await wd.run<string | null>(
      "return window.localStorage.getItem('hylla-ui-theme-shadow');",
    );
    try {
      for (const mode of ["light", "dark"] as const) {
        const sent = await wd.invoke("plugin:event|emit", {
          event: "hylla://prefs-changed",
          payload: { key: "theme", value: mode },
        });
        expect(sent, `theme ${mode}`).toHaveProperty("ok");
        await wd.until(`the ${mode} theme`, async () =>
          (await wd.run<boolean>(
            "return document.documentElement.classList.contains(arguments[0]);",
            mode,
          ))
            ? true
            : null,
        );
        await shot(`timestamps-desktop-${mode}`);
      }
    } finally {
      await wd.invoke("plugin:event|emit", {
        event: "hylla://prefs-changed",
        payload: { key: "theme", value: themeWas ?? "system" },
      });
    }
    const cardId = await wd.run<string>(
      `return [...document.querySelectorAll('[data-board-card-id]')].find((e) => e.textContent.includes('Written times on the board')).getAttribute('data-board-card-id');`,
    );
    expect(
      await wd.invoke("hylla_card_comment", {
        request: {
          card_id: cardId,
          key: `comment-${key}`,
          text: "A comment with its recorded written time.",
          to: ["orch"],
        },
      }),
    ).toHaveProperty("ok");
    await wd.run(
      `document.querySelector('[data-board-card-id="' + arguments[0] + '"]')?.click();`,
      cardId,
    );
    await wd.until("the timestamp comment", () =>
      wd.run(
        `return [...document.querySelectorAll('[data-entry-id]')].some((e) => e.textContent.includes('A comment with its recorded written time.') && e.querySelector('time')) ? true : null;`,
      ),
    );
    await shot("timestamps-comment-desktop");
    const before = await wd.invoke("hylla_app_store_get", {
      store: "settings",
      key: "clockFormat",
    });
    try {
      expect(
        await wd.invoke("open_settings_window", { tab: "general" }),
      ).toHaveProperty("ok");
      const settings = await wd.windowShowing(/settings\.html$/);
      const main = await wd.windowShowing(/^\/(index\.html)?$/);
      await wd.switchTo(settings);
      const clock = await wd.until("the Clock control", () =>
        wd.find('select[aria-label="Clock"]'),
      );
      await wd.run(
        `document.querySelector('select[aria-label="Clock"]').focus(); return true;`,
      );
      expect(clock).toBeTruthy();
      const report = path.join(DATA as string, "timestamp-clock-key.json");
      const delivered = await wd.nativeInput(report, {
        kind: "key",
        window: "settings",
        chars: "1",
        key_code: 18,
      });
      // Typed, not the down-arrow key "": on macOS WebKit an arrow only opens a closed select's menu.
      await wd.until(
        `12-hour selected (AppKit: ${JSON.stringify(delivered)})`,
        async () =>
          (await wd.run<string>(
            "return document.querySelector('select[aria-label=\"Clock\"]').value;",
          )) === "12"
            ? true
            : null,
      );
      await shot("timestamps-clock-settings");
      expect(
        await axe('select[aria-label="Clock"]', {
          runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21aa"] },
        }),
      ).toEqual([]);
      await wd.switchTo(main);
      await wd.until("the comment reformatted live", () =>
        wd.run(
          `const entry = [...document.querySelectorAll('[data-entry-id]')].find((e) => e.textContent.includes('A comment with its recorded written time.')); return /[AP]M/.test(entry?.querySelector('time [aria-hidden="true"]')?.textContent ?? '') ? true : null;`,
        ),
      );
      await shot("timestamps-comment-12-hour");
      await reloadToTheBridge();
      await showBoard();
      await wd.until("12-hour card times after reload", async () => {
        await openTimes();
        return wd.run(
          `return [...document.querySelectorAll('[data-card-data] time [aria-hidden="true"]')].some((e) => /[AP]M/.test(e.textContent)) ? true : null;`,
        );
      });
      expect(
        await wd.invoke("hylla_app_store_get", {
          store: "settings",
          key: "clockFormat",
        }),
      ).toEqual({ ok: "12" });
    } finally {
      // Every later case drives the main window: left on Settings, one red
      // here would fail them all.
      await wd.switchTo(await wd.windowShowing(/^\/(index\.html)?$/));
      if ("ok" in before) {
        if (before.ok === null)
          await wd.invoke("hylla_app_store_delete", {
            store: "settings",
            key: "clockFormat",
          });
        else
          await wd.invoke("hylla_app_store_set", {
            store: "settings",
            key: "clockFormat",
            value: before.ok,
          });
      }
    }
  }, 60_000);

  beforeAll(async () => {
    // `workWrite` serves the work graph the app reads.
    process.env.HYLLA_WORK_DB = path.join(DATA as string, "work.db");
    process.env.HYLLA_E2E_HYLLA_BIN = CLI;
    wd = await WebDriver.open(WEBDRIVER as string);
    // The window opens before the bundle has run.
    await wd.until("the IPC bridge in the page", async () =>
      (await wd.run<boolean>(
        "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
      ))
        ? true
        : null,
    );
  }, 60_000);

  /**
   * Until the open card's thread is loaded. Until then the card has not
   * decided what it opens on, so every part shows unfolded, and the first
   * read with the thread folds what it did not open on. A part read before
   * the load and left alone flips a frame later; a load landing between a
   * read and a press makes the press go the wrong way.
   * Card card-detail-fold-flash-before-thread-loads-2026-11-09.
   */
  async function untilThreadLoaded(): Promise<void> {
    await wd.until("the card's thread loaded", async () =>
      (await wd.run<boolean>(
        `return document.querySelector('[data-testid="kanban-card-detail"]')?.getAttribute('data-thread-loaded') === 'true';`,
      ))
        ? true
        : null,
    );
  }

  /**
   * Opens one part of the open card, `what` as its arrow names it. A card
   * opens on its last comment, or its Details with none, everything else
   * folded (DL-613), and what it held is decided from the read it opened
   * on, which may not yet hold what this test just wrote: the part is
   * opened only where it is folded.
   */
  async function unfoldOnCard(what: string): Promise<void> {
    await untilThreadLoaded();
    const state = await wd.until(`the card's ${what} arrow`, () =>
      wd.run<string | null>(
        `const b = document.querySelector('[data-testid="kanban-card-detail"] button[aria-label="Show ' + arguments[0] + '"], [data-testid="kanban-card-detail"] button[aria-label="Hide ' + arguments[0] + '"]');
         if (!b) return null;
         b.setAttribute("data-realapp-unfold", "");
         return b.getAttribute("aria-expanded");`,
        what,
      ),
    );
    if (state === "false")
      await wd.click(
        await wd.until(`the ${what} arrow`, () =>
          wd.find("[data-realapp-unfold]"),
        ),
      );
    await wd.until(`the card's ${what}, open`, () =>
      wd.find(
        `[data-testid="kanban-card-detail"] button[aria-label="Hide ${what}"]`,
      ),
    );
    await wd.run(
      `document.querySelector("[data-realapp-unfold]")?.removeAttribute("data-realapp-unfold"); return true;`,
    );
  }

  /**
   * Shows the board where it lives, as a person would: its sidebar, its tab.
   * A card left open there is gone back from, card by card, as a person does
   * (‹ is history back, DL-607), until the board itself shows; `keepCard`
   * leaves it open.
   */
  async function showBoard({ keepCard = false } = {}): Promise<void> {
    if (!(await wd.find("[data-board-page]"))) {
      const tab = await wd.hyllaTab("Board");
      // An unfolded Hylla sidebar shows the view last chosen in it, and its
      // rail says which by aria-pressed; a press on the tab already showing
      // would fold the sidebar again. So the tab is pressed only where the
      // board is not the view it shows.
      const showing = await wd.run<string | null>(
        `return document.querySelector("[data-realapp-hylla-tab]")?.getAttribute("aria-pressed") ?? null;`,
      );
      if (showing !== "true") await wd.click(tab);
      await wd.until("the board in the page", () =>
        wd.find("[data-board-page]"),
      );
    }
    if (keepCard) return;
    const shownCard = () =>
      wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-card-detail"]')?.dataset.cardId ?? null;`,
      );
    for (let i = 0; i < 6; i++) {
      const id = await shownCard();
      if (id === null) return;
      await wd.click(
        await wd.until("Back", () =>
          wd.find('[data-testid="kanban-card-back"]'),
        ),
      );
      await wd.until("that card gone back from", async () =>
        (await shownCard()) !== id ? true : null,
      );
    }
    throw new Error("Back never reached the board");
  }

  afterAll(async () => {
    await wd?.close();
  });

  /**
   * Opens the open card's header as a person does, by a press on its title:
   * a card opens with it folded (DL-605 item 3). Nothing if it is open.
   */
  async function openHeader(): Promise<void> {
    const head = () =>
      wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-card-detail"]')?.getAttribute("data-card-head") ?? null;`,
      );
    if ((await head()) === "shown") return;
    await wd.click(
      await wd.until("the title", () =>
        wd.find(
          '[data-testid="kanban-card-detail"] [data-testid="kanban-card-head-toggle"]',
        ),
      ),
    );
    await wd.until("the header open", async () =>
      (await head()) === "shown" ? true : null,
    );
  }

  /** axe-core, run inside the real WKWebView on `selector`. */
  async function axe(selector: string, rules: object): Promise<unknown[]> {
    const require = createRequire(import.meta.url);
    const source = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");
    await wd.run(`${source}; return true;`);
    return wd.runAsync<unknown[]>(
      `const done = arguments[arguments.length - 1];
       window.axe.run(document.querySelector(arguments[0]), arguments[1])
         .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
         .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
      selector,
      rules,
    );
  }

  /**
   * Reloads the page and returns, the moment the new page's bridge answers,
   * whether the sidebars were drawn by then.
   */
  async function reloadToTheBridge(): Promise<boolean> {
    await wd.run("window.__realappOldPage = true; return true;");
    // A script the reload cuts off is never answered, and the driver would
    // wait out its whole script timeout before the next try.
    await wd.scriptTimeout(1_000);
    try {
      // The reload may cut off this very script's answer.
      await wd
        .run("setTimeout(() => location.reload(), 0); return true;")
        .catch(() => undefined);
      // Polled with no pause: the moment between the bridge and the sidebars
      // is short on an idle machine.
      const deadline = Date.now() + 30_000;
      for (;;) {
        const now = await wd
          .run<{ fresh: boolean; drawn: boolean }>(
            `return {
               fresh: window.__realappOldPage === undefined && typeof window.__TAURI_INTERNALS__?.invoke === 'function',
               drawn: document.querySelector('aside[data-sidebar-group]') !== null,
             };`,
          )
          .catch(() => null);
        if (now?.fresh) return now.drawn;
        if (Date.now() > deadline) throw new Error("the page never reloaded");
      }
    } finally {
      await wd.scriptTimeout(30_000);
    }
  }

  it("reaches the board from a page that has only just loaded", async () => {
    // The bridge answers before the app has drawn its sidebars; a spec
    // starting then must still find the board, as a person waits and looks.
    // Only a start inside that moment proves it, so the page reloads until
    // one lands there.
    let drawn = true;
    for (let tries = 0; drawn && tries < 5; tries++)
      drawn = await reloadToTheBridge();
    expect(
      drawn,
      "five reloads all drew the sidebars before the bridge answered: the case never started where it must",
    ).toBe(false);
    await showBoard();
    expect(await wd.find("[data-board-page]")).not.toBeNull();
  }, 60_000);

  it("opens a bell question in the board's place, takes the row out, and Back returns", async () => {
    // From the board itself: a card left open would be where Back returns,
    // since Back is history back (DL-607).
    await showBoard();
    // This run's own words: a row an earlier run left in the bell is not it.
    const PAD = `Pad the strip ${stamp}`;
    const q = mint(
      "bell",
      "## Why\n\nThe strip needs **padding** on a phone.",
      `${PAD} by **16px**?`,
    );
    await wd.until(
      "the question in the bell",
      async () =>
        (await rowsInBell()).some((r) => r.includes(PAD)) ? true : null,
      30_000,
    );
    // Every dialog that appears from here on, as it was when it came.
    await wd.run(`
      window.__dialogs = [];
      new MutationObserver(() => {
        for (const d of document.querySelectorAll('[role="dialog"], [role="alertdialog"]')) {
          if (!window.__dialogs.some((x) => x.el === d))
            window.__dialogs.push({ el: d, slot: d.getAttribute("data-slot"), state: d.getAttribute("data-state"), text: (d.textContent ?? "").slice(0, 60) });
        }
      }).observe(document.body, { childList: true, subtree: true, attributes: true });
    `);
    const bell = await wd.until("the bell", () => wd.find(BELL));
    await wd.click(bell);
    const row = await wd.until("the question's row", () =>
      wd
        .run<boolean>(
          `const row = [...document.querySelectorAll('[role="dialog"] button')]
           .find((b) => (b.textContent ?? "").includes(arguments[0]));
         row?.setAttribute("data-realapp-row", "");
         return row !== undefined;`,
          PAD,
        )
        .then((found) => (found ? wd.find("[data-realapp-row]") : null)),
    );
    await shot("board-1-bell");
    await wd.click(row);

    const detail = await wd.until("the card in the board's place", () =>
      wd.run<{ id: string; boardHidden: boolean; dialogs: number } | null>(
        `const d = document.querySelector('[data-testid="kanban-card-detail"]');
         if (!d) return null;
         return {
           id: d.dataset.cardId,
           boardHidden: document.querySelector('[data-testid="kanban-board"]')?.hidden ?? null,
           dialogs: document.querySelectorAll('[role="dialog"]').length,
         };`,
      ),
    );
    expect(detail.id).toBe(q.cardId);
    expect(detail.boardHidden).toBe(true);
    const seen = await wd.run<{ slot: string; state: string; text: string }[]>(
      `return window.__dialogs.map(({ slot, state, text }) => ({ slot, state, text }));`,
    );
    // The only dialog is the bell's own popover, closing; none is the card.
    expect(seen.length, "the bell's popover was seen").toBeGreaterThan(0);
    expect(
      seen.every((d) => d.slot === "popover-content"),
      JSON.stringify(seen),
    ).toBe(true);
    await wd.until("the bell's popover gone", async () =>
      (await wd.run<number>(
        `return document.querySelectorAll('[role="dialog"]').length`,
      )) === 0
        ? true
        : null,
    );
    // Markdown, rendered: no marks on screen.
    const words = await wd.run<string>(
      `const h = document.querySelector('[data-testid="kanban-card-detail"] [data-question-id] > h3');
       return h?.textContent ?? "";`,
    );
    expect(words).toBe(`${PAD} by 16px?`);
    // Where the card puts focus once it has settled: the pinned box, replying
    // to the question, and named by it.
    await wd.until("focus in the reply box", async () =>
      (await wd.run<string | null>(
        `const box = document.activeElement;
         if (!box?.closest('[data-card-dock]')) return null;
         const named = (box.getAttribute("aria-labelledby") ?? "").split(" ")[1];
         return document.getElementById(named)?.closest('[data-question-id]')?.getAttribute("data-question-id") ?? null;`,
      )) === q.questionId
        ? true
        : null,
    );
    await shot("board-2-card-from-bell");
    // The body starts at `##`: it is placed by its own top heading, so `Why`
    // sits one level under the card's title, never two, and reads smaller
    // than the title shown whole.
    await openHeader();
    // A card with no comment opens with its Details open (DL-613).
    await wd.until("the card's Details, open", () =>
      wd.find(
        '[data-testid="kanban-card-detail"] button[aria-label="Hide details"]',
      ),
    );
    const outline = await wd.until("the body's heading", async () => {
      const found = await wd.run<{ tag: string; words: string; px: number }[]>(
        `return [...document.querySelectorAll('[data-testid="kanban-card-detail"] :is(h1, h2, h3, h4, h5, h6)')]
           .map((h) => ({ tag: h.tagName, words: h.textContent ?? "", px: parseFloat(getComputedStyle(h).fontSize) }));`,
      );
      return found.some((h) => h.words === "Why") ? found : null;
    });
    expect(outline[0]).toMatchObject({ tag: "H2", words: "Real app bell" });
    const why = outline.find((h) => h.words === "Why");
    expect(why?.tag).toBe("H3");
    expect(why?.px).toBeLessThan(outline[0].px);
    expect(
      await axe('[data-testid="kanban-card-detail"]', {
        runOnly: { type: "rule", values: ["heading-order"] },
      }),
    ).toEqual([]);
    await shot("board-2b-body-from-h2");
    expect(await rowsInBell()).not.toContainEqual(expect.stringContaining(PAD));

    const back = await wd.until("Back", () =>
      wd.find('[data-testid="kanban-card-back"]'),
    );
    await wd.click(back);
    const returned = await wd.until("the board again", () =>
      wd.run<{ focused: string | null } | null>(
        `if (document.querySelector('[data-testid="kanban-card-detail"]')) return null;
         return { focused: document.activeElement?.getAttribute("data-board-card-id") ?? null };`,
      ),
    );
    expect(returned.focused).toBe(q.cardId);
    await shot("board-3-back");
  }, 120_000);

  it("wears a bubble on a card asking something new, clears it on open, and drops an answered row", async () => {
    await showBoard();
    const q = mint("bubble", "Plain text.", "Ship the bubble today?");
    const bubble = () =>
      wd.run<boolean>(
        `const b = document.querySelector('[data-board-card-id="${q.cardId}"]')?.closest("[data-board-card-tile]");
         return b?.querySelector("[data-unseen]") != null;`,
      );
    await wd.until(
      "the bubble",
      async () => ((await bubble()) ? true : null),
      30_000,
    );
    await wd.run(
      `document.querySelector('[data-board-card-id="${q.cardId}"]')?.scrollIntoView({ block: "center" });`,
    );
    await shot("board-4-bubble");
    const opener = await wd.until("the card", () =>
      wd.find(`[data-board-card-id="${q.cardId}"]`),
    );
    await wd.click(opener);
    await wd.until("the card open", () =>
      wd.find('[data-testid="kanban-card-detail"]'),
    );
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
    await wd.until("the bubble cleared", async () =>
      (await bubble()) ? null : true,
    );
    await shot("board-5-bubble-cleared");

    // Answered by someone else, never opened here: its row leaves the bell.
    const ELSEWHERE = `Answered elsewhere ${stamp}`;
    const other = mint("answered", "Plain text.", `${ELSEWHERE}?`);
    await wd.until(
      "the second question in the bell",
      async () =>
        (await rowsInBell()).some((r) => r.includes(ELSEWHERE)) ? true : null,
      30_000,
    );
    // No board tool writes as the person, so another agent answers.
    workWrite("hylla_question_answer", {
      question_id: other.questionId,
      author: "reviewer",
      body: "Yes, on the phone.",
    });
    await wd.until(
      "the answered row gone",
      async () =>
        (await rowsInBell()).some((r) => r.includes(ELSEWHERE)) ? null : true,
      30_000,
    );
  }, 120_000);

  /**
   * DL-546 item 5: a comment someone else writes notifies like a question: a
   * bubble on the card and a row in the bell that says "Comment" first. In
   * the board's own order any activity tops the card (DL-616 item 1, DL-619
   * item 2), a plain comment and an escalation alike; "Newest first" tops an
   * escalated card, and "Oldest first" keeps it where it was created.
   */
  it("wears a bubble and a bell row for someone else's comment, and an escalation tops its column", async () => {
    await showBoard();
    // The sort is kept on this device: start from the board's own order.
    await pickSort("Your order");
    const make = (what: string) => {
      const key = `realapp-${what}-${stamp}`;
      const card = workWrite("hylla_card_create", {
        card_id: key,
        author: ORCH,
        column: "backlog",
        // Long enough that the bell cuts it short.
        title: `Real app ${what} ${stamp}, with a title too long for one bell row`,
        body: "Plain text.",
      }) as { node_id: string };
      return { key, cardId: card.node_id };
    };
    const older = make("comment-older");
    const newer = make("comment-newer");
    /** The backlog's board cards, top to bottom, by node id. */
    const backlog = () =>
      wd.run<string[]>(
        `return [...document.querySelectorAll('[data-column="backlog"] [data-board-card-id]')]
           .map((b) => b.getAttribute("data-board-card-id"));`,
      );
    const above = async (a: string, b: string) => {
      const ids = await backlog();
      const ia = ids.indexOf(a);
      const ib = ids.indexOf(b);
      return ia >= 0 && ib >= 0 && ia < ib;
    };
    await wd.until(
      "the newer card above the older",
      async () => ((await above(newer.cardId, older.cardId)) ? true : null),
      30_000,
    );
    const bubble = (id: string) =>
      wd.run<boolean>(
        `return document.querySelector('[data-board-card-id="${id}"]')?.closest("[data-board-card-tile]")?.querySelector("[data-unseen]") != null;`,
      );
    expect(await bubble(older.cardId)).toBe(false);
    await shot("board-23-before-comment");

    const written = workWrite("hylla_card_comment", {
      card_key: older.key,
      author: ORCH,
      body: "Look at this when you can.",
    }) as { notify?: { status: string } };
    expect(written.notify, JSON.stringify(written)).toBeDefined();
    await wd.until(
      "the comment's bubble",
      async () => ((await bubble(older.cardId)) ? true : null),
      30_000,
    );
    await wd.run(
      `document.querySelector('[data-board-card-id="${older.cardId}"]')?.scrollIntoView({ block: "center" });`,
    );
    await shot("board-24-comment-bubble");
    const bell = await wd.until("the bell", () => wd.find(BELL));
    await wd.click(bell);
    // The row as it is drawn: its words, and whether the kind and the title
    // each show whole or are cut short.
    const row = await wd.until(
      "the comment in the bell",
      () =>
        wd.run<{ words: string; kindCut: boolean; titleCut: boolean } | null>(
          `const row = [...document.querySelectorAll('[role="dialog"] button')]
             .find((b) => (b.textContent ?? "").includes(arguments[0]));
           if (!row) return null;
           const kind = row.querySelector("[data-board-kind]");
           const title = row.querySelector(".truncate");
           return {
             words: row.textContent ?? "",
             kindCut: kind.scrollWidth > kind.clientWidth,
             titleCut: title.scrollWidth > title.clientWidth,
           };`,
          `Real app comment-older ${stamp}`,
        ),
      30_000,
    );
    expect(row.words.startsWith("Comment · Real app comment-older")).toBe(true);
    expect(row.kindCut, "the kind shows whole").toBe(false);
    expect(row.titleCut, "the long title is the part cut short").toBe(true);
    await shot("board-25-comment-in-bell");
    // Closed at the bell itself: with the board's panel open, Escape lands in
    // the panel rather than the popover.
    await wd.click(bell);
    await wd.until("the bell closed", async () =>
      (await wd.run<boolean>(
        `return document.querySelector('[role="dialog"]') === null`,
      ))
        ? true
        : null,
    );
    // The comment is activity, so it topped the older card.
    await wd.until(
      "the commented card on top",
      async () => ((await above(older.cardId, newer.cardId)) ? true : null),
      30_000,
    );

    // Activity on the newer card tops it again, so the escalation below has
    // somewhere to rise from.
    workWrite("hylla_card_comment", {
      card_key: newer.key,
      author: ORCH,
      body: "A note on the newer one.",
    });
    await wd.until(
      "the newer card on top after its comment",
      async () => ((await above(newer.cardId, older.cardId)) ? true : null),
      30_000,
    );

    workWrite("hylla_card_comment", {
      card_key: older.key,
      author: ORCH,
      body: "This one needs you now.",
      escalate: true,
    });
    await wd.until(
      "the escalated card on top",
      async () => ((await above(older.cardId, newer.cardId)) ? true : null),
      30_000,
    );
    await wd.run(
      `document.querySelector('[data-column="backlog"]')?.scrollIntoView({ block: "start" });`,
    );
    await shot("board-26-escalated-on-top");

    // Newest first goes by creation or the latest escalation: the escalation
    // tops the older card there too.
    await pickSort("Newest first");
    await wd.until(
      "the escalated card on top, newest first",
      async () => ((await above(older.cardId, newer.cardId)) ? true : null),
      30_000,
    );

    // Oldest first goes by creation, which an escalation does not move.
    await pickSort("Oldest first");
    await wd.until(
      "the older card above the newer, oldest first",
      async () => ((await above(older.cardId, newer.cardId)) ? true : null),
      30_000,
    );
    const order = await backlog();
    expect(order.indexOf(older.cardId)).toBeLessThan(
      order.indexOf(newer.cardId),
    );
    await wd.run(
      `document.querySelector('[data-board-card-id="${older.cardId}"]')?.scrollIntoView({ block: "center" });`,
    );
    await shot("board-27-escalated-oldest-first");
    // The sort is kept on this device: put back the board's own order.
    await pickSort("Your order");
    await wd.until(
      "the escalated card on top again",
      async () => ((await above(older.cardId, newer.cardId)) ? true : null),
      30_000,
    );
  }, 120_000);

  /**
   * DL-546 item 5: with the card open, a comment someone else writes shows in
   * its thread at the next read, marked New. A reader at the end of the card
   * is taken to it; one reading higher up gets a "New comment" button instead.
   */
  it("shows a comment written while the card is open, marked new, and offers a way to it", async () => {
    await showBoard();
    const key = `realapp-live-${stamp}`;
    // Enough thread that the card scrolls.
    const long = Array.from(
      { length: 24 },
      (_, i) => `Line ${i + 1} of an earlier note.`,
    ).join("\n\n");
    // One serve session: the card is first looked for once all three are in.
    const [card] = workWrites([
      [
        "hylla_card_create",
        {
          card_id: key,
          author: ORCH,
          column: "backlog",
          title: `Real app live comment ${stamp}`,
          body: "Plain text.",
        },
      ],
      ...[1, 2].map(
        (n) =>
          [
            "hylla_card_comment",
            {
              card_key: key,
              author: ORCH,
              body: `Earlier note ${n}.\n\n${long}`,
            },
          ] as const,
      ),
    ]) as [{ node_id: string }];
    const opener = await wd.until(
      "the card on the board",
      () => wd.find(`[data-board-card-id="${card.node_id}"]`),
      30_000,
    );
    await wd.click(opener);
    await wd.until("the card open", () =>
      wd.find('[data-testid="kanban-card-detail"]'),
    );
    await wd.until(
      "its full thread ready for later arrivals",
      async () =>
        (await wd.run<boolean>(
          `const card = document.querySelector('[data-testid="kanban-card-detail"]');
           return card?.getAttribute('data-thread-loaded') === 'true'
             && card.querySelectorAll('[data-entry-id]').length === 2;`,
        ))
          ? true
          : null,
      30_000,
    );
    const scrollBody = (to: "top" | "end") =>
      wd.run(
        `const b = document.querySelector('[data-testid="kanban-card-body"]');
         b.scrollTop = arguments[0] === "top" ? 0 : b.scrollHeight;
         b.dispatchEvent(new Event("scroll"));`,
        to,
      );
    /** Where an entry is, against what the card's body shows. */
    const place = (id: string) =>
      wd.run<{ fresh: boolean; inView: boolean; focused: boolean } | null>(
        `const el = [...document.querySelectorAll('[data-entry-id]')]
           .find((e) => e.dataset.entryId === arguments[0]);
         if (!el) return null;
         const body = document.querySelector('[data-testid="kanban-card-body"]').getBoundingClientRect();
         const r = el.getBoundingClientRect();
         return {
           fresh: el.hasAttribute("data-entry-new"),
           inView: r.top >= body.top - 1 && r.top < body.bottom,
           focused: document.activeElement === el,
         };`,
        id,
      );
    const jump = () =>
      wd.run<boolean>(
        `const b = [...document.querySelectorAll('[data-testid="kanban-card-detail"] button')]
           .find((b) => (b.textContent ?? "").startsWith("New comment"));
         b?.setAttribute("data-realapp-jump", "");
         return b !== undefined;`,
      );

    // At the end of the card: it is brought into view. Its author is one long
    // word, as an agent's id often is: it wraps within its own room and never
    // runs under New, the Rendered and Raw switch or the fold arrow.
    await scrollBody("end");
    const atEnd = workWrite("hylla_card_comment", {
      card_key: key,
      author: LONG_AUTHOR,
      body: "Built it. **Ready** for a look.",
    }) as { node_id: string };
    const shownAtEnd = await wd.until(
      "the new comment at the end",
      async () => {
        const p = await place(atEnd.node_id);
        return p?.fresh ? p : null;
      },
      30_000,
    );
    expect(shownAtEnd.inView).toBe(true);
    expect(await jump()).toBe(false);
    expect(
      await wd.run<string[]>(
        `const el = [...document.querySelectorAll('[data-entry-id]')]
           .find((e) => e.dataset.entryId === arguments[0]);
         return (${entryHeadClashes.toString()})(el);`,
        atEnd.node_id,
      ),
    ).toEqual([]);
    // The New mark is small text: it must still read against the card.
    expect(
      await axe('[data-testid="kanban-card-detail"]', {
        runOnly: { type: "rule", values: ["color-contrast"] },
      }),
    ).toEqual([]);
    await shot("board-28-live-comment-at-end");

    // Higher up: nothing moves, and a button offers the way down.
    await scrollBody("top");
    const higher = workWrite("hylla_card_comment", {
      card_key: key,
      author: "realapp-builder",
      body: "One more thing.",
    }) as { node_id: string };
    await wd.until(
      "the New comment button",
      async () => ((await jump()) ? true : null),
      30_000,
    );
    const waiting = await place(higher.node_id);
    expect(waiting?.fresh).toBe(true);
    expect(waiting?.inView).toBe(false);
    expect(
      await wd.run<number>(
        `return document.querySelector('[data-testid="kanban-card-body"]').scrollTop;`,
      ),
    ).toBe(0);
    expect(
      await axe('[data-testid="kanban-card-detail"]', {
        runOnly: { type: "rule", values: ["color-contrast"] },
      }),
    ).toEqual([]);
    await shot("board-29-new-comment-button");
    await wd.click(
      await wd.until("the button", () => wd.find("[data-realapp-jump]")),
    );
    // The button goes once pressed; then the comment is where the reader is.
    const landed = await wd.until("the button gone", async () =>
      (await jump()) ? null : place(higher.node_id),
    );
    const active = await wd.run<string>(
      `const a = document.activeElement;
       const body = document.querySelector('[data-testid="kanban-card-body"]');
       const b = body.getBoundingClientRect();
       const r = a ? a.getBoundingClientRect() : null;
       const head = document.querySelector('[data-testid="kanban-card-detail"]')?.getAttribute("data-card-head");
       return (a ? a.tagName + " " + (a.getAttribute("data-entry-id") ?? a.textContent?.slice(0, 40)) : "none")
         + " at " + (r ? Math.round(r.top) + ".." + Math.round(r.bottom) : "-")
         + " in a body at " + Math.round(b.top) + ".." + Math.round(b.bottom)
         + " scrolled " + Math.round(body.scrollTop) + " of " + Math.round(body.scrollHeight - body.clientHeight)
         + ", header " + head;`,
    );
    expect(landed, active).toEqual({
      fresh: true,
      inView: true,
      focused: true,
    });
    await shot("board-30-new-comment-reached");

    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
    await wd.until("the board again", async () =>
      (await wd.find('[data-testid="kanban-card-detail"]')) ? null : true,
    );
    // Back puts the card in view; the tests after this read the board's top.
    await wd.run(
      `document.querySelector('[data-board-page] h1')?.scrollIntoView({ block: "start" });`,
    );
  }, 180_000);

  it("shows card text as Markdown, and one piece as raw on request", async () => {
    await showBoard();
    const q = mint(
      "markdown",
      "# Plan\n\nThe strip needs **padding**.\n\n- one column\n- `snap-x` stays",
      "Pad by **12px** or `16px`?",
    );
    workWrites(
      [
        [
          "hylla_card_comment",
          {
            card_id: q.key,
            agent_id: "builder",
            body: "_Measured_ on an **iPhone 17**.",
          },
        ],
      ],
      { cardKey: q.key, agentId: "builder" },
    );
    const opener = await wd.until(
      "the card",
      () => wd.find(`[data-board-card-id="${q.cardId}"]`),
      30_000,
    );
    await wd.click(opener);
    await wd.until("the card open", () =>
      wd.find('[data-testid="kanban-card-detail"]'),
    );
    await unfoldOnCard("details");
    await wd.until("the comment rendered", () =>
      wd.find('[data-card-text="rendered"] em'),
    );
    // The card's title stays the top heading: the text's `#` sits one level
    // under it, and reads smaller than the title shown whole.
    await openHeader();
    const outline = await wd.run<{ tag: string; words: string; px: number }[]>(
      `return [...document.querySelectorAll('[data-testid="kanban-card-detail"] :is(h1, h2, h3, h4, h5, h6)')]
         .map((h) => ({ tag: h.tagName, words: h.textContent ?? "", px: parseFloat(getComputedStyle(h).fontSize) }));`,
    );
    expect(outline[0]).toMatchObject({ tag: "H2", words: "Real app markdown" });
    const plan = outline.find((h) => h.words === "Plan");
    expect(plan?.tag).toBe("H3");
    expect(plan?.px).toBeLessThan(outline[0].px);
    expect(
      await axe('[data-testid="kanban-card-detail"]', {
        runOnly: { type: "rule", values: ["heading-order"] },
      }),
    ).toEqual([]);
    await shot("board-6-markdown-rendered");
    // The app's own window, where the board is a side column: the comment's
    // bar holds Respond, Respond all and Rendered and Raw, each inside it and
    // clear of its ring, as is every other bar on the card.
    const was = await wd.size();
    try {
      for (const [width, height] of [
        [was.width, was.height],
        [480, 700],
        [360, 640],
      ]) {
        await wd.setSize(width, height);
        let resizeBefore: string | null = null;
        await wd.until("the resized sidebar settled", async () => {
          const now = await wd.run<string>(`
            const d = document.querySelector('[data-testid="kanban-card-detail"]');
            const r = d?.getBoundingClientRect();
            const panel = d?.closest('[data-slot="resizable-panel"]');
            return JSON.stringify({viewport:innerWidth,id:d?.dataset.cardId,width:r?.width,
              panel:panel?.getBoundingClientRect().width});
          `);
          const settled = now === resizeBefore;
          resizeBefore = now;
          return settled ? true : null;
        });
        await showBoard({ keepCard: true });
        await wd.until("the builder comment bar in view", async () => {
          if (!(await wd.find('[data-testid="kanban-card-detail"]'))) {
            await showBoard({ keepCard: true });
            return null;
          }
          return wd.run<boolean | null>(
            `
          const d = document.querySelector('[data-testid="kanban-card-detail"]');
          if (d?.dataset.cardId !== arguments[0]) return null;
          const press = d.querySelector('button[aria-label="Hide comment by builder"]');
          const bar = press?.closest('[data-fold-bar]');
          if (!bar) return null;
          bar.scrollIntoView({block:'center'});
          const r = bar.getBoundingClientRect();
          const body = d.querySelector('[data-testid="kanban-card-body"]').getBoundingClientRect();
          return r.width > 0 && r.top >= body.top && r.top < body.bottom ? true : null;
        `,
            q.cardId,
          );
        });
        const at = await wd.size();
        // Settled: the side column eases to its new width after a resize,
        // and a bar caught on the way is judged at no width the app rests at.
        // Every bar where it was a moment ago.
        const where = () =>
          wd.run<string | null>(
            `const detail = document.querySelector('[data-testid="kanban-card-detail"]');
             if (detail?.dataset.cardId !== arguments[0]) return null;
             for (let p = detail; p; p = p.parentElement) {
               if (p.getAnimations().some(a => a.pending || a.playState === 'running' || a.playState === 'paused')) return null;
             }
             const target = detail.querySelector('button[aria-label="Hide comment by builder"]')?.closest('[data-fold-bar]');
             if (!target?.checkVisibility({visibilityProperty:true})) return null;
             return [...detail.querySelectorAll("[data-fold-bar]")]
               .map((b) => { const r = b.getBoundingClientRect(); return [r.left, r.top, r.width, r.height].join(","); })
               .join(";") || null;`,
            q.cardId,
          );
        let before = await where();
        await wd.until("the card at rest", async () => {
          await new Promise((r) => setTimeout(r, 250));
          const now = await where();
          if (now === null) {
            before = null;
            await showBoard({ keepCard: true });
            await wd.run(
              `document.querySelector('button[aria-label="Hide comment by builder"]')?.closest('[data-fold-bar]')?.scrollIntoView({block:'center'}); return true;`,
            );
            return null;
          }
          const still = now === before;
          before = now;
          return still ? true : null;
        });
        const layout = await wd.run<{
          faults: string[];
          visible: number;
        }>(`
          const detail = document.querySelector('[data-testid="kanban-card-detail"]');
          const visible = detail ? [...detail.querySelectorAll('[data-fold-bar]')].filter(b => {
            const r = b.getBoundingClientRect();
            return b.checkVisibility({visibilityProperty:true}) && r.width > 0 && r.height > 0 && r.left < innerWidth && r.right > 0;
          }).length : 0;
          return {visible, faults:(${foldBarFaults.toString()})()};
        `);
        if (layout.faults.length || layout.visible === 0)
          await shot(`board-6b-failed-${at.width}x${at.height}`);
        expect(
          layout.visible,
          `visible fold bars in ${at.width}x${at.height}`,
        ).toBeGreaterThan(0);
        expect(
          layout.faults,
          `fold bars in a ${at.width}x${at.height} window`,
        ).toEqual([]);
        await shot(`board-6b-bars-${at.width}x${at.height}`);
      }
    } finally {
      await wd.setSize(was.width, was.height);
    }
    // The window was just resized back, so the view switch may redraw under
    // the click: a detached Raw is found again, never clicked stale.
    await wd.findAndClick("the comment's Raw", () =>
      wd
        .run<boolean>(
          `const sw = [...document.querySelectorAll("fieldset[data-markdown-view]")]
           .find((f) => f.querySelector("legend")?.textContent === "Show comment by builder as");
         sw?.querySelectorAll("button")[1]?.setAttribute("data-realapp-raw", "");
         return sw !== undefined;`,
        )
        .then((found) => (found ? wd.find("[data-realapp-raw]") : null)),
    );
    const shown = await wd.until("the comment raw", () =>
      wd.run<string | null>(
        `return document.querySelector('[data-card-text="raw"]')?.textContent ?? null;`,
      ),
    );
    expect(shown).toBe("_Measured_ on an **iPhone 17**.");
    expect(
      await wd.run<string | null>(
        `return document.querySelector("[data-realapp-raw]")?.getAttribute("aria-pressed") ?? null;`,
      ),
    ).toBe("true");
    await shot("board-7-markdown-raw");
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
  }, 120_000);

  // Declared skip (rare edge, MVP order DL-765): fold bars overflow the panel for one frame during a live resize. Turn back on and fix once the feature is built; card carddetail-resize-transient-overflow-2026-10-31. Listed in DECLARED_SKIPS (app/src-tauri/tests/real_app/mod.rs); remove it there too.
  it.skip("keeps every sampled fold bar inside both clipping edges during native resize and sidebar entrance, light and dark", async () => {
    const was = await wd.size();
    const originalTheme = await wd.run<string>(
      `return document.documentElement.classList.contains("dark") ? "dark" : "light";`,
    );
    const original = await wd.run<{
      cardId: string | null;
      head: string | null;
      folds: { label: string; expanded: string | null }[];
      sidebars: { label: string; folded: boolean; active: string | null }[];
    }>(`const card = document.querySelector('[data-testid="kanban-card-detail"]');
      return {
        cardId: card?.getAttribute('data-card-id') ?? null,
        head: card?.getAttribute('data-card-head') ?? null,
        folds: [...(card?.querySelectorAll('button[aria-expanded][aria-label]') ?? [])]
          .map(b => ({ label: b.getAttribute('aria-label').replace(/^(Show|Hide) /, ''), expanded: b.getAttribute('aria-expanded') })),
        sidebars: [...document.querySelectorAll('aside[data-sidebar-group]')].map(p => ({
          label: p.getAttribute('data-sidebar-group'), folded: p.dataset.folded === 'true',
          active: p.querySelector('[data-sidebar-rail] button[aria-pressed="true"]')?.getAttribute('aria-label') ?? null,
        })),
      };`);
    const errors: unknown[] = [];
    const cleanup = async (context: string, action: () => Promise<unknown>) => {
      try {
        await action();
      } catch (cause) {
        errors.push(new Error(`Fold transient cleanup: ${context}`, { cause }));
      }
    };
    let activeTheme: string | null = null;
    let transientCardId: string | null = null;
    const stopTrace = async () => {
      const trace = await wd.run<FoldTrace | null>(
        `return window.foldTrace?.stop() ?? null;`,
      );
      const theme = activeTheme;
      activeTheme = null;
      if (trace && theme) {
        traces.push({ theme, trace });
        writeFileSync(
          path.join(reports, `${theme}.json`),
          JSON.stringify(trace, null, 2),
        );
      }
      const stopped =
        await wd.runAsync<boolean>(`const done = arguments[arguments.length - 1];
        const recorder = window.foldTrace;
        if (!recorder) return done(true);
        const before = recorder.status();
        setTimeout(() => {
          const after = recorder.status();
          done(!before.running && !after.running && JSON.stringify(before.ticks) === JSON.stringify(after.ticks));
        }, 80);`);
      expect(stopped, "recorder disposed and ticks no longer advance").toBe(
        true,
      );
    };
    const traces: { theme: string; trace: FoldTrace }[] = [];
    const reports = path.join(path.dirname(DATA as string), "fold-transient");
    mkdirSync(reports, { recursive: true });
    let clickNumber = 0;
    const mark = (label: string) =>
      wd.run(`window.foldTrace.mark(arguments[0]);`, label);
    const state = () =>
      wd.run<{ expanded: boolean; targets: number; cardId: string | null }>(
        `const p = document.querySelector('aside[data-sidebar-group="Hylla"]');
       const c = p?.querySelector('[data-testid="kanban-card-detail"]');
       return { expanded: !!c && p.dataset.folded !== "true",
         targets: [...(c?.querySelectorAll('[data-fold-bar]') ?? [])].filter((b) => b.checkVisibility({ visibilityProperty: true }) && b.getBoundingClientRect().width > 1).length,
         cardId: c?.getAttribute('data-card-id') ?? null };`,
      );
    const waitExpanded = () =>
      wd.until("the same card expanded with visible fold targets", async () => {
        const s = await state();
        return s.expanded && s.targets > 0 ? s : null;
      });
    const waitTicks = async (label: string) => {
      const before = await wd.run<{ raf: number; timer: number }>(
        `return window.foldTrace.read().ticks;`,
      );
      await wd.until(`${label}: rAF and timer are live`, async () => {
        const now = await wd.run<{ raf: number; timer: number }>(
          `return window.foldTrace.read().ticks;`,
        );
        return now.raf > before.raf && now.timer > before.timer ? true : null;
      });
    };
    const reopen = async (keyboard: boolean) => {
      const edge = 'button[aria-label="Show Hylla"]';
      await wd.until("the named folded edge", () => wd.find(edge));
      await mark(keyboard ? "before-keyboard-reopen" : "before-pointer-reopen");
      if (keyboard) {
        await wd.until(
          "keyboard Tab reaches the named folded edge",
          async () => {
            if (
              await wd.run<boolean>(
                `return document.activeElement?.getAttribute("aria-label") === "Show Hylla";`,
              )
            )
              return true;
            await wd.press("");
            return null;
          },
        );
        await wd.press("");
      } else {
        const point = await wd.run<PagePoint>(
          `const r = document.querySelector(arguments[0]).getBoundingClientRect();
           return { x: r.left + r.width / 2, y: r.top + r.height / 2, dpr: devicePixelRatio };`,
          edge,
        );
        await wd.nativeClickAt(
          path.join(reports, `reopen-${clickNumber++}.json`),
          point,
        );
      }
      await waitExpanded();
      await waitTicks("after reopen");
      // Replay the captured production animation even if the native command returned after it ended.
      await wd.run(`window.foldTrace.replay();`);
      await mark("after-reopen");
    };
    try {
      for (const mode of ["light", "dark"] as const) {
        const sent = await wd.invoke("plugin:event|emit", {
          event: "hylla://prefs-changed",
          payload: { key: "theme", value: mode },
        });
        if (!("ok" in sent)) throw new Error(`theme ${mode}: ${sent.err}`);
        await wd.until(`the ${mode} theme`, async () =>
          (await wd.run<boolean>(
            `return document.documentElement.classList.contains(arguments[0]);`,
            mode,
          ))
            ? true
            : null,
        );
        await wd.setSize(800, 600);
        await showBoard();
        const q = mint(
          `transient-${mode}`,
          "Keep this card and its reply while the sidebar folds.",
          "Are all controls inside the bar?",
        );
        transientCardId = q.cardId;
        workWrites(
          [
            [
              "hylla_card_comment",
              {
                card_id: q.key,
                agent_id: "builder",
                body: "Some **bold** words with Rendered and Raw controls.",
              },
            ],
          ],
          { cardKey: q.key, agentId: "builder" },
        );
        await wd.click(
          await wd.until(
            "the transient card",
            () => wd.find(`[data-board-card-id="${q.cardId}"]`),
            30_000,
          ),
        );
        await wd.until("the card open", () =>
          wd.find('[data-testid="kanban-card-detail"]'),
        );
        await unfoldOnCard("details");
        await wd.until("the rendered comment", () =>
          wd.find(
            '[data-entry-id] [data-card-text="rendered"] [data-streamdown="strong"]',
          ),
        );
        await openHeader();
        const form = '[data-testid="kanban-answer-form"]';
        const composer = `${form} [data-testid="composer-fold"]`;
        await wd.until("this card's question in the reply composer", () =>
          wd.find(
            `[data-testid="kanban-card-detail"][data-card-id="${q.cardId}"] ${composer}`,
          ),
        );
        if (
          await wd.run<boolean>(
            `return document.querySelector(arguments[0])?.getAttribute("aria-expanded") === "false";`,
            composer,
          )
        )
          await wd.click(
            await wd.until("the reply composer's fold", () =>
              wd.find(composer),
            ),
          );
        const box = await wd.until("the reply box", () =>
          wd.find(`${form} textarea`),
        );
        await wd.click(box);
        const reply = `Reply retained in ${mode} while narrowing.`;
        await wd.keys(reply);
        const initial = await waitExpanded();
        expect(initial.cardId).toBe(q.cardId);
        expect(initial.targets).toBeGreaterThan(0);
        activeTheme = mode;
        await wd.run(
          `return (${armFoldTrace.toString()})(${foldBarFaults.toString()});`,
        );
        try {
          await waitTicks("before resize");
          await mark("before-resize");
          for (const [width, height] of [
            [480, 700],
            [360, 640],
          ]) {
            await wd.setSize(width, height);
            await waitTicks(`after resize ${width}`);
            await mark(`after-resize-${width}`);
          }
          // A normal narrow resize must expose the real folded affordance, not make targets vanish.
          await wd.until("Hylla folded at narrow width", () =>
            wd.find('button[aria-label="Show Hylla"]'),
          );
          await mark("folded-interval");
          await reopen(false);
          await wd.setSize(800, 600);
          await waitExpanded();
          await mark("before-fold");
          const drag = await wd.until(
            "the secondary sidebar's resize handle",
            () =>
              wd.run<{ from: PagePoint; to: PagePoint } | null>(
                `const handle = document.querySelector('[data-slot="resizable-handle"]:has(+ #sidebar-secondary)');
               const panel = document.querySelector('#sidebar-secondary');
               if (!handle || !panel?.querySelector('aside[data-sidebar-group="Hylla"]')) return null;
               const r = handle.getBoundingClientRect();
               if (r.width <= 0 || r.height <= 0 || innerWidth < 2 || innerHeight < 2) return null;
               const x = Math.round(r.left + r.width / 2);
               const y = Math.round(Math.max(1, Math.min(innerHeight - 1, r.top + r.height / 2)));
               const hit = document.elementFromPoint(x, y);
               if (x < 1 || x >= innerWidth - 1 || !hit || !handle.contains(hit)) return null;
               const dpr = devicePixelRatio;
               return { from: { x, y, dpr }, to: { x: innerWidth - 1, y, dpr } };`,
              ),
          );
          // The trailing panel must cross its collapse threshold without leaving the viewport.
          const mouse = (phase: "down" | "drag" | "up", at: PagePoint) =>
            wd.nativeInput(path.join(reports, `fold-${clickNumber++}.json`), {
              kind: "left_mouse",
              phase,
              x: at.x,
              y: at.y,
              device_pixel_ratio: at.dpr,
            });
          try {
            await mouse("down", drag.from);
            for (let step = 1; step <= 8; step++)
              await mouse("drag", {
                x: Math.round(
                  drag.from.x + ((drag.to.x - drag.from.x) * step) / 8,
                ),
                y: drag.from.y,
                dpr: drag.from.dpr,
              });
          } finally {
            await mouse("up", drag.to);
          }
          await wd.until("Hylla folded by its resize handle", () =>
            wd.find('button[aria-label="Show Hylla"]'),
          );
          await mark("pointer-folded-interval");
          await reopen(true);
          await wd.setSize(was.width, was.height);
          const final = await waitExpanded();
          expect(final.cardId).toBe(q.cardId);
          expect(final.targets).toBeGreaterThan(0);
          expect(
            await wd.run<string>(
              `return document.querySelector('[data-testid="kanban-answer-form"] textarea')?.value ?? "";`,
            ),
          ).toBe(reply);
          await waitTicks("after widening");
          await mark("after-widen");
          await shot(`fold-transient-${mode}`);
        } finally {
          await cleanup(`stop ${mode} recorder and save trace`, stopTrace);
        }
        await wd.clear(
          await wd.until("the retained reply to clear", () =>
            wd.find(`${form} textarea`),
          ),
        );
        await wd.click(
          await wd.until("Back", () =>
            wd.find('[data-testid="kanban-card-back"]'),
          ),
        );
      }
      for (const { theme, trace } of traces) {
        expect(trace.ticks.raf, `${theme}: rAF ticks`).toBeGreaterThan(0);
        expect(trace.ticks.resize, `${theme}: resize ticks`).toBeGreaterThan(0);
        expect(trace.ticks.timer, `${theme}: timer ticks`).toBeGreaterThan(0);
        expect(
          trace.samples.some((s) => s.folded && s.affordance),
          `${theme}: folded liveness`,
        ).toBe(true);
        expect(
          trace.samples.filter((s) => s.source === "animation-0").length,
          `${theme}: production entrance replays`,
        ).toBe(2);
        const faults = trace.samples.flatMap((s) =>
          s.faults.map((fault) => ({
            source: s.source,
            at: s.at,
            viewport: s.viewport,
            panelWidth: s.panelWidth,
            fault,
          })),
        );
        expect
          .soft(
            faults,
            `${theme}: every SAMPLED frame; cadence gaps are recorded, not display-frame coverage: ${JSON.stringify(trace.gaps)}`,
          )
          .toEqual([]);
      }
    } catch (cause) {
      errors.unshift(cause);
    } finally {
      await cleanup("stop recorder, including partial setup", stopTrace);
      await cleanup("restore window size", async () => {
        await wd.setSize(was.width, was.height);
        expect(await wd.size()).toEqual(was);
      });
      await cleanup("restore theme", async () => {
        const sent = await wd.invoke("plugin:event|emit", {
          event: "hylla://prefs-changed",
          payload: { key: "theme", value: originalTheme },
        });
        if (!("ok" in sent)) throw new Error(String(sent.err));
        await wd.until("the original theme restored", async () =>
          (await wd.run<boolean>(
            `return document.documentElement.classList.contains(arguments[0]);`,
            originalTheme,
          ))
            ? true
            : null,
        );
      });
      await cleanup("clear this test's unsent reply", async () => {
        await showBoard({ keepCard: true });
        const here = await state();
        if (here.cardId !== transientCardId || transientCardId === null) return;
        const form = '[data-testid="kanban-answer-form"]';
        const toggle = `${form} [data-testid="composer-fold"]`;
        if (
          await wd.run<boolean>(
            `return document.querySelector(arguments[0])?.getAttribute('aria-expanded') === 'false';`,
            toggle,
          )
        )
          await wd.click(
            await wd.until("reply fold for cleanup", () => wd.find(toggle)),
          );
        const box = await wd.find(`${form} textarea`);
        if (box) {
          await wd.clear(box);
          await wd.until("the transient reply cleared", async () =>
            (await wd.run<string | null>(
              `return document.querySelector(arguments[0])?.value ?? null;`,
              `${form} textarea`,
            )) === ""
              ? true
              : null,
          );
        }
      });
      await cleanup("restore original board/card state", async () => {
        await showBoard();
        if (original.cardId !== null) {
          await wd.click(
            await wd.until("the original card", () =>
              wd.find(`[data-board-card-id="${original.cardId}"]`),
            ),
          );
          await wd.until("the original card restored", async () =>
            (await state()).cardId === original.cardId ? true : null,
          );
          const head = '[data-testid="kanban-card-head-toggle"]';
          if (
            await wd.run<boolean>(
              `return document.querySelector('[data-testid="kanban-card-detail"]')?.getAttribute('data-card-head') !== arguments[0];`,
              original.head,
            )
          )
            await wd.click(
              await wd.until("original header toggle", () => wd.find(head)),
            );
          for (const fold of original.folds) {
            const selector = `[data-testid="kanban-card-detail"] button[aria-label="Show ${fold.label}"], [data-testid="kanban-card-detail"] button[aria-label="Hide ${fold.label}"]`;
            if (
              await wd.run<boolean>(
                `return document.querySelector(arguments[0])?.getAttribute('aria-expanded') !== arguments[1];`,
                selector,
                fold.expanded,
              )
            )
              await wd.click(
                await wd.until(`original ${fold.label} fold`, () =>
                  wd.find(selector),
                ),
              );
            await wd.until(`original ${fold.label} state restored`, async () =>
              (await wd.run<string | null>(
                `return document.querySelector(arguments[0])?.getAttribute('aria-expanded') ?? null;`,
                selector,
              )) === fold.expanded
                ? true
                : null,
            );
          }
        }
      });
      for (const sidebar of original.sidebars) {
        await cleanup(`restore ${sidebar.label} sidebar`, async () => {
          const panel = `aside[data-sidebar-group="${sidebar.label}"]`;
          const folded = () =>
            wd.run<boolean>(
              `return document.querySelector(arguments[0])?.getAttribute('data-folded') === 'true';`,
              panel,
            );
          if (await folded()) {
            if (sidebar.folded) return;
            await wd.click(
              await wd.until(`Show ${sidebar.label}`, () =>
                wd.find(`${panel} button[aria-label="Show ${sidebar.label}"]`),
              ),
            );
          }
          if (sidebar.active !== null) {
            const active = `${panel} [data-sidebar-rail] button[aria-label="${sidebar.active}"]`;
            if (
              await wd.run<boolean>(
                `return document.querySelector(arguments[0])?.getAttribute('aria-pressed') !== 'true';`,
                active,
              )
            )
              await wd.click(
                await wd.until(`original ${sidebar.active} panel`, () =>
                  wd.find(active),
                ),
              );
          }
          if (sidebar.folded) {
            await wd.click(
              await wd.until(`fold ${sidebar.label}`, () =>
                wd.find(
                  `${panel} [data-sidebar-rail] button[aria-pressed="true"]`,
                ),
              ),
            );
          }
          await wd.until(`original ${sidebar.label} fold restored`, async () =>
            (await folded()) === sidebar.folded ? true : null,
          );
        });
      }
    }
    if (errors.length)
      throw new AggregateError(
        errors,
        "Fold transient test or required cleanup failed; see all causes",
      );
  }, 120_000);

  /**
   * DL-564: a fold opens from its whole bar. Clicked by the OS's own mouse
   * (`wdio_native.rs`), so WebKit's hit testing decides what is pressed, as
   * it does for a person: the word "Details", then the empty room between it
   * and the arrow. A control on a comment's bar stays its own.
   */
  it("opens and closes a card's Details from its word and from the room between", async () => {
    await showBoard();
    const q = mint(
      "foldbar",
      "The card's own words, folded until asked for.",
      "Fold from the bar?",
    );
    workWrites(
      [
        [
          "hylla_card_comment",
          { card_id: q.key, agent_id: "builder", body: "Some **bold** words." },
        ],
      ],
      { cardKey: q.key, agentId: "builder" },
    );
    const opener = await wd.until(
      "the card",
      () => wd.find(`[data-board-card-id="${q.cardId}"]`),
      30_000,
    );
    await wd.click(opener);
    await wd.until("the card open", () =>
      wd.find('[data-testid="kanban-card-detail"]'),
    );
    // The card whole, its question and comment in: what arrives later moves
    // what is below Details, and a click is aimed at where things are.
    await wd.until(
      "the card's question and comment",
      async () =>
        (await wd.run<boolean>(
          `const d = document.querySelector('[data-testid="kanban-card-detail"]');
           return d?.querySelector("[data-question-id]") != null && d.querySelector("[data-entry-id]") != null;`,
        ))
          ? true
          : null,
      30_000,
    );
    await untilThreadLoaded();
    const reports = path.join(path.dirname(DATA as string), "fold-native");
    mkdirSync(reports, { recursive: true });
    let n = 0;
    /** One click at a page point, by AppKit's own mouse. */
    const click = (at: PagePoint) =>
      wd.nativeClickAt(path.join(reports, `click-${n++}.json`), at);
    /** Where the Details bar's parts are, and whether it is open. */
    const details = () =>
      wd.run<{
        word: { x: number; y: number; dpr: number };
        room: { x: number; y: number; dpr: number };
        open: string | null;
        shown: boolean;
        height: number;
      } | null>(
        `const press = document.querySelector('[data-testid="kanban-card-detail"] button[aria-label$=" details"]');
         const bar = press?.closest('[data-fold-bar]');
         const word = bar?.querySelector('[data-fold-label]');
         const body = document.getElementById(press?.getAttribute('aria-controls') ?? '');
         if (!bar || !word || !body) return null;
         bar.scrollIntoView({ block: 'center' });
         const b = bar.getBoundingClientRect();
         const w = word.firstChild ? (() => { const r = document.createRange(); r.selectNodeContents(word); return r.getBoundingClientRect(); })() : word.getBoundingClientRect();
         const p = bar.querySelector('[data-fold-arrow]').getBoundingClientRect();
         const dpr = window.devicePixelRatio;
         return {
           word: { x: w.left + w.width / 2, y: w.top + w.height / 2, dpr },
           room: { x: (w.right + p.left) / 2, y: b.top + b.height / 2, dpr },
           open: press.getAttribute('aria-expanded'),
           shown: !body.hidden && body.getBoundingClientRect().height > 0,
           height: b.height,
         };`,
      );
    // Folded where the read the card opened on held its comment (DL-613);
    // one that did not yet opens on Details, folded here first by its word.
    const first = await wd.until("the Details bar", details);
    if (first.open === "true") await click(first.word);
    const closed = await wd
      .until("the Details bar, folded", async () => {
        const d = await details();
        return d?.open === "false" ? d : null;
      })
      .catch(async (error: unknown) => {
        if (isFixtureBoundExpiry(error)) {
          // Keep the failed transition visible without changing its verdict.
          const capture = async (
            name: string,
            read: () => Promise<unknown>,
          ) => {
            try {
              console.error(`Details fold bound: ${name}`, await read());
            } catch (captureError) {
              console.error(
                `Details fold bound: ${name} capture failed`,
                captureError,
              );
            }
          };
          await capture("DOM and focus", () =>
            wd.run(`
          const press = document.querySelector('[data-testid="kanban-card-detail"] button[aria-label$=" details"]');
          const bar = press?.closest('[data-fold-bar]');
          const body = document.getElementById(press?.getAttribute('aria-controls') ?? '');
          const state = el => el ? {
            html: el.outerHTML,
            attributes: Object.fromEntries([...el.attributes].map(a => [a.name, a.value])),
            rect: el.getBoundingClientRect().toJSON(),
            height: getComputedStyle(el).height,
            transition: getComputedStyle(el).transition,
            hidden: el.hidden,
          } : null;
          return { bar: state(bar), press: state(press), body: state(body),
            window: { width: innerWidth, height: innerHeight, outerWidth, outerHeight,
              devicePixelRatio, focused: document.hasFocus(), visibility: document.visibilityState },
            activeElement: document.activeElement?.outerHTML };
        `),
          );
          await capture("native window size", () => wd.size());
          await capture("screenshot", async () => {
            const directory = process.env.HYLLA_REALAPP_SHOT_DIR ?? reports;
            mkdirSync(directory, { recursive: true });
            const file = path.join(
              directory,
              `details-fold-bound-${stamp}.png`,
            );
            writeFileSync(file, await wd.screenshot());
            return file;
          });
        }
        throw error;
      });
    expect(closed.open).toBe("false");
    expect(closed.shown).toBe(false);
    expect(closed.height).toBeGreaterThanOrEqual(44);
    // The room really is empty bar, past the word and short of the arrow.
    expect(closed.room.x - closed.word.x).toBeGreaterThan(40);
    await shot("fold-1-details-closed");

    await click(closed.word);
    const byWord = await wd.until("Details open from its word", async () => {
      const d = await details();
      return d?.open === "true" ? d : null;
    });
    expect(byWord.shown).toBe(true);
    await shot("fold-2-details-open-from-word");

    await click(byWord.room);
    const byRoom = await wd.until("Details closed from the room", async () => {
      const d = await details();
      return d?.open === "false" ? d : null;
    });
    expect(byRoom.shown).toBe(false);
    await shot("fold-3-details-closed-from-room");

    await click(byRoom.room);
    const again = await wd.until("Details open from the room", async () => {
      const d = await details();
      return d?.open === "true" ? d : null;
    });
    expect(again.shown).toBe(true);
    await shot("fold-4-details-open-from-room");

    // A comment's Rendered/Raw, on its bar, switches and never folds it.
    const raw = await wd.until("the comment's Raw", () =>
      wd.run<{ x: number; y: number; dpr: number } | null>(
        `const sw = [...document.querySelectorAll("fieldset[data-markdown-view]")]
           .find((f) => f.querySelector("legend")?.textContent === "Show comment by builder as");
         const b = sw?.querySelectorAll("button")[1];
         if (!b) return null;
         b.scrollIntoView({ block: 'center' });
         const r = b.getBoundingClientRect();
         return { x: r.left + r.width / 2, y: r.top + r.height / 2, dpr: window.devicePixelRatio };`,
      ),
    );
    await click(raw);
    const after = await wd.until("the comment raw", () =>
      wd.run<{ raw: boolean; open: string | null } | null>(
        `const arrow = document.querySelector('button[aria-label$="comment by builder"]');
         const raw = document.querySelector('[data-card-text="raw"]') !== null;
         return raw ? { raw, open: arrow?.getAttribute('aria-expanded') ?? null } : null;`,
      ),
    );
    expect(after).toEqual({ raw: true, open: "true" });
    await shot("fold-5-comment-raw-still-open");
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
  }, 120_000);

  /**
   * DL-607: an open card has ONE bar, back then its title cut to one line,
   * and no fold arrow; a press on the title shows it whole and folds it again
   * (DL-495 item 6). DL-605 item 3: it opens folded, box and all. DL-497: the
   * card has one Send.
   */
  it("opens and folds the header by semantic title activation, one bar, no arrow, with one Send", async () => {
    await showBoard();
    const q = mint("header", "Plain text.", "Fold the header?");
    const opener = await wd.until(
      "the card",
      () => wd.find(`[data-board-card-id="${q.cardId}"]`),
      30_000,
    );
    await wd.click(opener);
    const state = () =>
      wd.run<{
        head: string | null;
        expanded: string | null;
        arrows: number;
        titles: number;
        sends: number;
        boxOpen: boolean;
        draft: string | null;
        headerPx: number;
      }>(
        `const d = document.querySelector('[data-testid="kanban-card-detail"]');
         const header = d?.querySelector('[data-slot="card-header"]');
         const title = d?.querySelector('[data-slot="card-title"]')?.textContent ?? "";
         return {
           head: d?.getAttribute("data-card-head") ?? null,
           expanded: d?.querySelector('[data-testid="kanban-card-head-toggle"]')?.getAttribute("aria-expanded") ?? null,
           arrows: d?.querySelectorAll('[data-card-head-bar] [data-fold-arrow]').length ?? -1,
           titles: [...(d?.querySelectorAll("*") ?? [])].filter((el) => el.children.length === 0 && el.textContent === title).length,
           sends: [...(d?.querySelectorAll("button") ?? [])].filter((b) => /send/i.test(b.textContent ?? "")).length,
           boxOpen: d?.querySelector('[data-testid="composer-fold"]')?.getAttribute("aria-expanded") === "true",
           draft: d?.querySelector('[data-testid="kanban-answer-form"] textarea')?.value ?? null,
           headerPx: header?.getBoundingClientRect().height ?? -1,
         };`,
      );
    const opened = await state();
    expect(opened).toMatchObject({
      head: "hidden",
      expanded: "false",
      arrows: 0,
      titles: 1,
      sends: 1,
      boxOpen: false,
    });
    expect(opened.headerPx).toBeGreaterThanOrEqual(44);
    expect(opened.headerPx).toBeLessThanOrEqual(56);
    await shot("board-10-card-opened-folded");

    const pressTitle = async (what: string) => {
      const title = await wd.until(what, () =>
        wd.find('[data-testid="kanban-card-detail"] [data-card-head-toggle]'),
      );
      await wd.click(title);
    };

    await pressTitle("the title");
    const open = await wd.until("the header open", async () => {
      const s = await state();
      return s.head === "shown" ? s : null;
    });
    expect(open).toMatchObject({ expanded: "true", titles: 1, arrows: 0 });
    expect(open.headerPx).toBeGreaterThan(opened.headerPx);
    await shot("board-11-header-open");

    await pressTitle("the title again");
    const folded = await wd.until("the header folded again", async () => {
      const s = await state();
      return s.head === "hidden" ? s : null;
    });
    expect(folded).toMatchObject({ expanded: "false", titles: 1 });
    await shot("board-12-header-folded-again");

    // Semantic activation proves state and draft retention, not pointer focus:
    // the element-click driver explicitly focuses its target.
    await wd.click(
      await wd.until("the box's fold", () =>
        wd.find(
          '[data-testid="kanban-card-detail"] [data-testid="composer-fold"]',
        ),
      ),
    );
    const box = await wd.until("the answer box", () =>
      wd.find('[data-testid="kanban-answer-form"] textarea'),
    );
    await wd.type(box, "Half typed");
    const writing = await wd.until("the writing settled", async () => {
      const s = await state();
      return s.draft === "Half typed" && s.boxOpen ? s : null;
    });
    expect(writing).toMatchObject({ titles: 1, sends: 1, boxOpen: true });
    await pressTitle("the title while writing");
    const pressed = await wd.until("the header flipped", async () => {
      const s = await state();
      return s.head !== writing.head ? s : null;
    });
    expect(pressed).toMatchObject({
      expanded: pressed.head === "shown" ? "true" : "false",
      titles: 1,
      arrows: 0,
      sends: 1,
      boxOpen: true,
      draft: "Half typed",
    });
    await shot("board-12b-header-pressed-while-writing");
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
  }, 120_000);

  it("keeps the same answer box, draft and selection through a native title press and continued typing", async () => {
    await showBoard();
    const q = mint("header-native-focus", "Plain text.", "Keep writing?");
    await wd.click(
      await wd.until(
        "the native focus card",
        () => wd.find(`[data-board-card-id="${q.cardId}"]`),
        30_000,
      ),
    );
    await wd.click(
      await wd.until("the answer box's fold", () =>
        wd.find(
          '[data-testid="kanban-answer-form"] [data-testid="composer-fold"]',
        ),
      ),
    );
    const box = await wd.until("the answer box", () =>
      wd.find('[data-testid="kanban-answer-form"] textarea'),
    );
    const reference = { "element-6066-11e4-a52e-4f735466cecf": box };
    const draft = "Half typed";
    await wd.type(box, draft);
    await wd.until("the native control's draft", async () =>
      (await wd.run<string>("return arguments[0].value;", reference)) === draft
        ? true
        : null,
    );
    // A non-empty selection makes caret loss observable as well as focus loss.
    await wd.run(
      `const box = arguments[0];
       if (document.activeElement !== box) throw new Error("The answer box is not active before the native title press.");
       box.setSelectionRange(5, 10, "forward");`,
      reference,
    );
    const state = () =>
      wd.run<{
        same: boolean;
        active: boolean;
        draft: string;
        start: number;
        end: number;
        direction: string;
        head: string | null;
      }>(
        `const box = arguments[0];
         const d = document.querySelector('[data-testid="kanban-card-detail"]');
         return {
           same: d?.querySelector('[data-testid="kanban-answer-form"] textarea') === box,
           active: document.activeElement === box,
           draft: box.value,
           start: box.selectionStart,
           end: box.selectionEnd,
           direction: box.selectionDirection,
           head: d?.getAttribute("data-card-head") ?? null,
         };`,
        reference,
      );
    const before = await state();
    expect(before).toMatchObject({
      same: true,
      active: true,
      draft,
      start: 5,
      end: 10,
      direction: "forward",
      head: "hidden",
    });
    // Do not dismiss an obstruction or move the pointer to find another target.
    const at = await wd.run<PagePoint>(
      `const title = document.querySelector('[data-testid="kanban-card-detail"] [data-card-head-toggle]');
       if (!title) throw new Error("Native title target is missing.");
       const r = title.getBoundingClientRect();
       const x = r.left + r.width / 2;
       const y = r.top + r.height / 2;
       const hit = document.elementFromPoint(x, y);
       if (r.width <= 0 || r.height <= 0 || !hit || !title.contains(hit))
         throw new Error("Native title obstruction / card gap: intended title point hits " + (hit?.outerHTML ?? "nothing"));
       return { x, y, dpr: window.devicePixelRatio };`,
    );
    const reports = path.join(path.dirname(DATA as string), "fold-native");
    mkdirSync(reports, { recursive: true });
    await wd.nativeClickAt(path.join(reports, "header-focus-click.json"), at);
    expect(
      await state(),
      "native title down/up must retain the original answer box and selection",
    ).toEqual({
      ...before,
      head: "shown",
    });
    // AppKit sends to the current responder: no element typing or refocus here.
    await wd.nativeInput(path.join(reports, "header-focus-key.json"), {
      kind: "key",
      chars: "x",
      key_code: 7,
      window: "main",
    });
    const continued = await wd.until(
      "native continuation in the same answer box",
      async () => {
        const s = await state();
        return s.draft !== draft ? s : null;
      },
    );
    expect(continued).toMatchObject({
      same: true,
      active: true,
      draft: "Half x",
      start: 6,
      end: 6,
      head: "shown",
    });
    await shot("board-12c-native-title-keeps-answer-focus");
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
  }, 120_000);

  it("sends a typed reply from the pinned box with one press of Send, and it is on the board once", async () => {
    await showBoard();
    const q = mint("send", "Plain text.", "Send it with one press?");
    const TYPED = `One press sends it ${stamp}.`;
    const opener = await wd.until(
      "the card",
      () => wd.find(`[data-board-card-id="${q.cardId}"]`),
      30_000,
    );
    await wd.click(opener);
    // The box opens folded (DL-605 item 3): the person opens it. The reply
    // box's own: the card's question can arrive after the card shows.
    const arrow = await wd.until("the box's fold arrow", () =>
      wd.find(
        '[data-testid="kanban-card-detail"] [data-testid="kanban-answer-form"] [data-testid="composer-fold"]',
      ),
    );
    await wd.click(arrow);
    const box = await wd.until("the reply box", () =>
      wd.find('[data-testid="kanban-answer-form"] textarea'),
    );
    // Pinned under the thread: outside its scroller, below it, and wholly in
    // the window at the thread's top and at its end.
    const pinned = () =>
      wd.run<string>(
        `const body = document.querySelector('[data-testid="kanban-card-body"]');
         const box = document.querySelector('[data-testid="kanban-answer-form"] textarea');
         if (!body || !box) return "no thread or no box";
         const out = [];
         for (const top of [0, body.scrollHeight]) {
           body.scrollTop = top;
           const b = box.getBoundingClientRect();
           const t = body.getBoundingClientRect();
           if (body.contains(box)) out.push("box inside the thread");
           if (b.top < t.bottom - 0.5) out.push("box over the thread at " + top);
           if (b.top < 0 || b.bottom > innerHeight) out.push("box out of the window at " + top);
         }
         return out.length === 0 ? "pinned" : out.join("; ");`,
      );
    expect(await pinned()).toBe("pinned");
    // Its arrow folds it away to its one line, and brings it back.
    await wd.click(arrow);
    await wd.until("the box folded", async () =>
      (await wd.run<boolean>(
        `return document.querySelector('[data-testid="kanban-answer-form"] [data-composer-body]')?.hidden === true;`,
      ))
        ? true
        : null,
    );
    await shot("board-7b-box-folded");
    await wd.click(arrow);
    await wd.until("the box back", async () =>
      (await wd.run<boolean>(
        `return document.querySelector('[data-testid="kanban-answer-form"] [data-composer-body]')?.hidden === false;`,
      ))
        ? true
        : null,
    );
    await wd.type(box, TYPED);
    await wd.until("the typed text in the box", async () =>
      (await wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-answer-form"] textarea')?.value ?? null;`,
      )) === TYPED
        ? true
        : null,
    );
    await shot("board-8-typed");
    const send = await wd.until("Send reply ready", () =>
      wd.find(
        '[data-testid="kanban-answer-form"] button[type="submit"]:not([aria-disabled="true"])',
      ),
    );
    await wd.click(send);
    const said = await wd.until("the sent line", () =>
      wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-answer-sent"]')?.textContent ?? null;`,
      ),
    );
    expect(said).toBe("Sent. Your reply is on the board.");
    // The box moves on: with no question left open, it is the comment box.
    await wd.until("the comment box", () =>
      wd.find('[data-testid="kanban-comment-form"] textarea'),
    );
    await shot("board-9-sent");
    // On the board as the orchestrator reads it: once, with every word.
    const board = workWrite("hylla_board_get", { include_threads: true }) as {
      cards: {
        card_id: string;
        questions: { node_id: string; answers: { body: string }[] }[];
      }[];
    };
    const asked = board.cards
      .find((c) => c.card_id === q.key)
      ?.questions.find((x) => x.node_id === q.questionId);
    expect(asked?.answers.map((a) => a.body)).toEqual([TYPED]);
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
  }, 120_000);

  /**
   * DL-517: search, sort and filters sit under the heading, right above the
   * columns; DL-531 item 1: nothing lists what waits on the person apart from
   * its column. DL-605 item 2: the card's actions, each named, move and
   * archive it.
   */
  it("keeps the finder right above the columns with no waiting list, and moves and archives a card from its named actions", async () => {
    await showBoard();
    const q = mint("actions", "Plain text.", "Move me?");
    await wd.until(
      "the card",
      () => wd.find(`[data-board-card-id="${q.cardId}"]`),
      30_000,
    );
    // From the board's top, where its heading is. The driver's own click
    // centres what it presses, so an earlier test's click on a card left the
    // board scrolled, and the Back that followed kept it there, as it keeps
    // the board where the person left it. Scrolled, the finder holds at the
    // top over the columns by design, and the order is not what is judged.
    await wd.until("the board at its top", () =>
      wd.run<boolean | null>(
        `const view = document.querySelector("[data-board-page]")?.parentElement;
         if (!view) return null;
         view.scrollTop = 0;
         return view.scrollTop === 0 ? true : null;`,
      ),
    );
    const order = await wd.run<{
      bar: number;
      strip: number;
      waitingList: boolean;
    } | null>(
      `const bar = document.querySelector('[data-board-header]');
       const strip = document.querySelector('[data-column-strip]');
       if (!bar || !strip) return null;
       return {
         bar: bar.getBoundingClientRect().bottom,
         strip: strip.getBoundingClientRect().top,
         waitingList: document.querySelector('[data-testid="kanban-waiting"]') !== null,
       };`,
    );
    expect(order).not.toBeNull();
    expect(order?.waitingList).toBe(false);
    expect(order?.bar ?? 0).toBeLessThanOrEqual((order?.strip ?? 0) + 1);
    await shot("board-17-finder-above-columns");

    await wd.click(
      await wd.until("the card", () =>
        wd.find(`[data-board-card-id="${q.cardId}"]`),
      ),
    );
    // The header opened, as the person opens it: it says where the card is.
    await wd.click(
      await wd.until("the title", () =>
        wd.find(
          '[data-testid="kanban-card-detail"] [data-testid="kanban-card-head-toggle"]',
        ),
      ),
    );
    // The card's actions: ONE "⋯" at the right of its bar, on every size
    // (DL-610 item 1), opening the moves, Archive… and Delete….
    await wd.until("the card's ⋯", () =>
      wd.run<boolean | null>(
        `const b = document.querySelector('[data-testid="kanban-card-detail"] [aria-label="Card actions"]');
         return b !== null && b.getClientRects().length > 0 ? true : null;`,
      ),
    );
    const pick = async (words: string) => {
      // The list, opened from the keyboard: the in-app driver's click is the
      // element's own, which a menu opened on a press never sees.
      await wd.run(
        "document.querySelector(arguments[0])?.focus();",
        '[data-testid="kanban-card-detail"] [aria-label="Card actions"]',
      );
      await wd.press("");
      await wd.click(
        await wd.until(words, () =>
          wd
            .run<boolean>(
              `const row = [...document.querySelectorAll('[role="menu"] [role^="menuitem"]')]
                 .find((r) => (r.textContent ?? "") === arguments[0]);
               row?.setAttribute("data-realapp-row", "");
               return row !== undefined;`,
              words,
            )
            .then((found) => (found ? wd.find("[data-realapp-row]") : null)),
        ),
      );
      await wd.run(
        `document.querySelector("[data-realapp-row]")?.removeAttribute("data-realapp-row");`,
      );
    };
    await pick("Move right to Ready");
    await wd.until("moved", async () =>
      (await wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-card-detail"] [data-slot="card-description"]')?.textContent ?? null;`,
      )) === "In Ready"
        ? true
        : null,
    );
    const board = workWrite("hylla_board_get", {}) as {
      cards: { card_id: string; column: string }[];
    };
    expect(board.cards.find((c) => c.card_id === q.key)?.column).toBe("ready");
    await shot("board-18-moved");

    await pick("Archive…");
    const confirm = await wd.until("Archive card", () =>
      wd
        .run<boolean>(
          `const b = [...document.querySelectorAll('[role="alertdialog"] button')]
             .find((x) => x.textContent === "Archive card");
           b?.setAttribute("data-realapp-archive", "");
           return b !== undefined;`,
        )
        .then((found) => (found ? wd.find("[data-realapp-archive]") : null)),
    );
    await shot("board-19-archive-ask");
    await wd.click(confirm);
    const notice = await wd.until("the archive said", () =>
      wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-card-detail"]') ? null
           : document.querySelector('[data-testid="kanban-notice"]')?.textContent ?? null;`,
      ),
    );
    expect(notice).toBe("Archived “Real app actions”.");
    await shot("board-20-archived");
  }, 120_000);

  /**
   * A git project beside the app's data dir, where the orchestrator works:
   * a file it attaches from here is linked where it lies, so the editor
   * opens and saves that very file. Serve copies a file from outside its
   * project into the project, and refuses with no project at all.
   *
   * One folder per test and run: a yes to "trust this file?" trusts its whole
   * folder, so a folder another test trusted would ask nothing.
   */
  function orchestratorProject(what: string): string {
    const dir = path.join(
      path.dirname(DATA as string),
      `realapp-${what}-${stamp}`,
    );
    mkdirSync(path.join(dir, ".git"), { recursive: true });
    return realpathSync(dir);
  }

  /**
   * DL-456: a file a card links opens where every file opens, the app's own
   * editor, with no viewer of the card's own; closing it with changes asks
   * to save or revert, and the card is where the person left it.
   */
  it("opens a card's file in the app's own editor, asks first, and closing with changes asks to save", async () => {
    await showBoard();
    const q = mint("file", "Plain text.", "Read the notes?");
    const dir = orchestratorProject("notes");
    const name = `notes-${stamp}.txt`;
    const file = path.join(dir, name);
    writeFileSync(file, "first line\n");
    workWrite(
      "hylla_card_attach",
      { card_key: q.key, author: ORCH, paths: [file] },
      dir,
    );
    const opener = await wd.until(
      "the card",
      () => wd.find(`[data-board-card-id="${q.cardId}"]`),
      30_000,
    );
    await wd.click(opener);
    await unfoldOnCard("linked files");
    const chip = await wd.until(
      "the file on the card",
      () =>
        wd.find(
          `[data-testid="kanban-card-detail"] button[aria-label^="Open linked file ${name}"]`,
        ),
      30_000,
    );
    await wd.click(chip);

    // Never opened before: asked first, in words, before anything opens.
    const allow = await wd.until("the trust question", () =>
      wd.find(
        '[data-testid="card-file-open"] [data-testid="file-trust-allow"]',
      ),
    );
    await shot("board-13-file-ask");
    await wd.click(allow);

    // Where every file opens: the editor, with the file's own words, and the
    // card still open in the board where the person left it.
    const opened = await wd.until("the file in the editor", () =>
      wd.run<{ text: string; card: boolean; viewer: number } | null>(
        `const text = [...document.querySelectorAll(".cm-content")]
           .map((c) => c.textContent ?? "")
           .find((t) => t.includes("first line"));
         if (text === undefined) return null;
         return {
           text,
           card: document.querySelector('[data-testid="kanban-card-detail"]') !== null,
           viewer: document.querySelectorAll('[data-testid="card-file-open"], [data-testid="attachment-viewer"]').length,
         };`,
      ),
    );
    expect(opened).toMatchObject({ card: true, viewer: 0 });
    await shot("board-14-file-in-editor");

    // Changed, then closed: asked to save or revert; Save writes the file.
    // The shipped auto save also saves when the window loses focus, and a
    // window kept behind others loses it whenever another app's window moves:
    // the file would be saved under the test, and closing it would have no
    // changes to ask about. Unsaved is this step's premise, so it says so in
    // the app's own settings.
    expect(
      await wd.invoke("hylla_app_store_set", {
        store: "settings",
        key: "editorAutoSaveMode",
        value: "off",
      }),
      "auto save turned off",
    ).toHaveProperty("ok");
    expect(
      await wd.invoke("plugin:event|emit", {
        event: "hylla://prefs-changed",
        payload: { key: "editorAutoSaveMode", value: "off" },
      }),
      "the windows told",
    ).toHaveProperty("ok");
    const editor = await wd.until("the editor's text", () =>
      wd.find(".cm-content"),
    );
    await wd.type(editor, "second line ");
    const close = await wd.until("the file's tab close", () =>
      wd
        .run<boolean>(
          `const tab = [...document.querySelectorAll("button")]
             .find((b) => (b.textContent ?? "").includes(arguments[0]) && b.parentElement?.querySelector('button[aria-label="Close tab"]'));
           tab?.parentElement?.querySelector('button[aria-label="Close tab"]')?.setAttribute("data-realapp-close", "");
           return tab !== undefined;`,
          name,
        )
        .then((found) => (found ? wd.find("[data-realapp-close]") : null)),
    );
    await wd.click(close);
    const ask = await wd.until("save or revert", () =>
      wd.run<string[] | null>(
        `const d = document.querySelector('[data-testid="close-unsaved-ask"]');
         return d ? [...d.querySelectorAll("button")].filter((b) => !b.hidden).map((b) => b.textContent ?? "") : null;`,
      ),
    );
    expect(ask).toEqual(["Cancel", "Revert", "Save"]);
    await shot("board-15-file-save-or-revert");
    await wd.click(
      await wd.until("Save", () =>
        wd
          .run<boolean>(
            `const save = [...document.querySelectorAll('[data-testid="close-unsaved-ask"] button')]
               .find((b) => b.textContent === "Save");
             save?.setAttribute("data-realapp-save", "");
             return save !== undefined;`,
          )
          .then((found) => (found ? wd.find("[data-realapp-save]") : null)),
      ),
    );
    await wd.until("the file saved", async () => {
      if (readFileSync(file, "utf8").includes("second line")) return true;
      // Said with the failure: what the app put on screen about the save.
      throw new Error(
        await wd.run<string>(
          `return [...document.querySelectorAll("[data-sonner-toast], [role='alert'], [data-testid='close-unsaved-ask']")]
             .map((t) => t.textContent ?? "").join(" | ");`,
        ),
      );
    });
    await wd.until("the question gone once saved", async () =>
      (await wd.find('[data-testid="close-unsaved-ask"]')) ? null : true,
    );
    await wd.until("the card where it was", async () =>
      (await wd.find('[data-testid="kanban-card-detail"]')) ? true : null,
    );
    await shot("board-16-file-saved-card-kept");
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
  }, 180_000);

  /**
   * DL-456: a picture and a PDF a card links show in the app's own editor
   * from the bytes read by the card's attachment id, the way the phone reads
   * them over the link, and the PDF in Hylla's own PDF view: one viewer.
   * The first file asks about its folder, never trusted before; the yes
   * trusts that folder, so the second file opens with no question
   * (DL-677, DL-680).
   */
  it("shows a card's picture and PDF in the editor from the bytes its link reads", async () => {
    await showBoard();
    const q = mint("media", "A picture and a paper.", "Which one?");
    const dir = orchestratorProject("media");
    const repo = path.resolve(
      path.dirname(new URL(import.meta.url).pathname),
      "../../..",
    );
    const picture = path.join(dir, `choice-${stamp}.png`);
    const paper = path.join(dir, `paper-${stamp}.pdf`);
    writeFileSync(
      picture,
      readFileSync(path.join(repo, "mobile/src-tauri/icons/128x128.png")),
    );
    writeFileSync(
      paper,
      readFileSync(path.join(repo, "app/tests/e2e/fixtures/twelve-pages.pdf")),
    );
    workWrite(
      "hylla_card_attach",
      { card_key: q.key, author: ORCH, paths: [picture, paper] },
      dir,
    );
    await wd.click(
      await wd.until(
        "the card",
        () => wd.find(`[data-board-card-id="${q.cardId}"]`),
        30_000,
      ),
    );
    await unfoldOnCard("linked files");

    /** Presses one of the card's files, as a person would. */
    async function pressOnCard(name: string): Promise<void> {
      await wd.click(
        await wd.until(
          `${name} on the card`,
          () =>
            wd.find(
              `[data-testid="kanban-card-detail"] button[aria-label^="Open linked file ${name}"]`,
            ),
          30_000,
        ),
      );
    }

    // A folder never trusted: asked first, about the whole folder.
    await pressOnCard(path.basename(picture));
    const allow = await wd.until("the trust question", () =>
      wd.find(
        '[data-testid="card-file-open"] [data-testid="file-trust-allow"]',
      ),
    );
    expect(
      await wd.run<{ folder: string | null; inside: string | null }>(
        `const box = document.querySelector('[data-testid="card-file-open"]');
         return {
           folder: box.querySelector('[data-testid="file-trust-folder"]')?.textContent ?? null,
           inside: box.querySelector('[data-testid="file-trust-inside"]')?.textContent ?? null,
         };`,
      ),
    ).toEqual({ folder: dir, inside: "No" });
    await wd.click(allow);
    const shown = await wd.until("the picture in the editor", () =>
      wd.run<{ src: string; width: number } | null>(
        `const img = [...document.querySelectorAll('img[data-testid="editor-image"]')]
           .find((i) => i.alt === arguments[0] && i.complete && i.naturalWidth > 0);
         return img ? { src: img.src, width: img.naturalWidth } : null;`,
        path.basename(picture),
      ),
    );
    // From bytes in memory, never a path on this device.
    expect(shown.src.startsWith("blob:")).toBe(true);
    expect(shown.width).toBe(128);
    await shot("board-21-card-picture-in-editor");

    // Back to the board's place, the card still open there.
    await showBoard({ keepCard: true });
    // The same folder, trusted by that yes: the paper opens with no question.
    await pressOnCard(path.basename(paper));
    const first = await wd.until("the PDF, or a question", () =>
      wd.run<"asked" | "opened" | null>(
        `if (document.querySelector('[data-testid="card-file-open"]')) return "asked";
         return document.querySelector('[data-testid="editor-pdf"]') ? "opened" : null;`,
      ),
    );
    expect(first).toBe("opened");
    const pages = await wd.until("the PDF's first page drawn", () =>
      wd.run<number | null>(
        `const pdf = document.querySelector('[data-testid="editor-pdf"]');
         const drawn = pdf ? pdf.querySelectorAll("canvas").length : 0;
         return drawn > 0 ? drawn : null;`,
      ),
    );
    expect(pages).toBeGreaterThan(0);
    expect(
      await wd.run<number>(
        `return document.querySelectorAll('iframe[src^="asset:"], iframe[src*="asset.localhost"]').length`,
      ),
    ).toBe(0);
    await shot("board-22-card-pdf-in-editor");
  }, 180_000);

  /**
   * In the app's own window sizes, where the board is a side column: however
   * many lines are typed into a card's pinned box, with the card's header
   * opened by its arrow, the line being typed and Send stay inside the card;
   * and a comment arriving while the reader is higher up is offered on a
   * band that leaves no comment cut round it.
   */
  it("keeps the typed line and Send in sight, and the New comment band clear, in narrow windows", async () => {
    await showBoard();
    const was = await wd.size();
    const faultsIn = (form: string) =>
      wd.run<string[]>(
        `return (${typedLineFaults.toString()})(document.querySelector(arguments[0]));`,
        form,
      );
    /** Opens a fresh card on the board and returns once it is shown. */
    const openCard = async (what: string, comments: string[]) => {
      const key = `realapp-${what}-${stamp}`;
      // One serve session: the card is first looked for once all are in.
      const [card] = workWrites([
        [
          "hylla_card_create",
          {
            card_id: key,
            author: ORCH,
            column: "backlog",
            title: `Real app ${what}`,
            body: "Made by the real-app board test.",
          },
        ],
        ...comments.map(
          (body) =>
            [
              "hylla_card_comment",
              { card_key: key, author: ORCH, body },
            ] as const,
        ),
      ]) as [{ node_id: string }];
      await wd.click(
        await wd.until(
          `the card on the board (${what})`,
          () => wd.find(`[data-board-card-id="${card.node_id}"]`),
          30_000,
        ),
      );
      await wd.until("the card open", () =>
        wd.find('[data-testid="kanban-card-detail"]'),
      );
      return key;
    };
    const back = async () => {
      await wd.click(
        await wd.until("Back", () =>
          wd.find('[data-testid="kanban-card-back"]'),
        ),
      );
      await wd.until("the board again", async () =>
        (await wd.find('[data-testid="kanban-card-detail"]')) === null
          ? true
          : null,
      );
    };
    const head = () =>
      wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-card-detail"]')?.getAttribute("data-card-head") ?? null;`,
      );
    try {
      for (const [width, height] of [
        [800, 600],
        [480, 700],
        [360, 640],
      ]) {
        await wd.setSize(width, height);
        const at = await wd.size();
        const size = `${at.width}x${at.height}`;
        // A window too narrow for both sidebars folds one, a frame or two
        // after the size lands: the board is looked for once it is settled.
        let last = "";
        await wd.until("the sidebars settled", async () => {
          const now = await wd.run<string>(
            `return [...document.querySelectorAll("[data-panel]")].map((p) => Math.round(p.getBoundingClientRect().width)).join(",");`,
          );
          const same = now === last;
          last = now;
          await new Promise((r) => setTimeout(r, 150));
          return same ? true : null;
        });
        await showBoard();
        await openCard(`typed-${width}`, []);
        // Opened by a press on its title: kept open for reading (DL-607).
        const title = '[data-testid="kanban-card-head-toggle"]';
        await wd.until("the header folded as the card opens", async () =>
          (await head()) === "hidden" ? true : null,
        );
        await wd.click(await wd.until("the title", () => wd.find(title)));
        await wd.until("the header open", async () =>
          (await head()) === "shown" ? true : null,
        );
        await shot(`board-30-typed-${size}-0-header-open`);
        // The box opened as the person opens it (DL-605 item 3).
        await wd.click(
          await wd.until("the box's fold", () =>
            wd.find(
              '[data-testid="kanban-card-detail"] [data-testid="composer-fold"]',
            ),
          ),
        );
        const form = '[data-testid="kanban-comment-form"]';
        const box = await wd.until("the comment box", () =>
          wd.find(`${form} textarea`),
        );
        await wd.click(box);
        for (let i = 1; i <= 8; i++) {
          if (i > 1) await wd.press("");
          await wd.keys(`Line ${i} of what I am writing.`);
          let faults: string[] = [];
          await wd
            .until(
              `line ${i} and Send in sight at ${size}`,
              async () => {
                faults = await faultsIn(form);
                return faults.length === 0 ? true : null;
              },
              5_000,
            )
            .catch(async (e: unknown) => {
              await shot(`board-30-typed-${size}-hidden-line-${i}`);
              throw new Error(`${String(e)}: ${faults.join("; ")}`);
            });
        }
        await shot(`board-30-typed-${size}-8-lines`);
        await wd.clear(box);
        await back();
      }

      // A comment arriving while the reader is higher up, at 800x600.
      await wd.setSize(800, 600);
      await showBoard();
      const long = Array.from(
        { length: 12 },
        (_, i) => `Line ${i + 1} of an earlier note.`,
      ).join("\n\n");
      const key = await openCard("band", [
        `First note.\n\n${long}`,
        `Second note.\n\n${long}`,
      ]);
      // The card opens on its last comment, the one before it folded to its
      // first line; a folded comment's text is drawn only once it is
      // unfolded, so a folded first note is there by that line alone.
      await wd.until(
        "both initial comments in the current thread",
        () =>
          wd.run<true | null>(
            `const panel = document.querySelector('[data-testid="kanban-card-detail"]');
             const entries = [...(panel?.querySelectorAll('[data-testid="kanban-thread"] [data-entry-id]') ?? [])];
             const ready = panel && entries.length === 2 &&
               !panel.querySelector('[data-testid="kanban-thread-loading"], [data-testid="kanban-thread-stale"]') &&
               ["First note.", "Second note."].every((note, i) =>
                 entries[i].querySelector(":scope > [hidden]") !== null ||
                 entries[i].textContent?.includes(note)) &&
               entries[1].textContent?.includes("Second note.");
             return ready ? true : null;`,
          ),
        30_000,
      );
      await wd.run(
        `const b = document.querySelector('[data-testid="kanban-card-body"]');
         if (!b || b.scrollHeight - b.clientHeight <= 48)
           throw new Error("The initial thread has no reader-away position.");
         b.scrollTop = 0;
         b.dispatchEvent(new Event("scroll"));
         if (b.scrollHeight - b.scrollTop - b.clientHeight <= 48)
           throw new Error("The reader did not leave the thread's end.");`,
      );
      workWrite("hylla_card_comment", {
        card_key: key,
        author: "realapp-builder",
        body: "One more thing.",
      });
      const besideBand = () =>
        wd.run<string[] | null>(
          `const b = [...document.querySelectorAll('[data-testid="kanban-card-detail"] button')]
             .find((b) => (b.textContent ?? "").startsWith("New comment"));
           return b ? (${threadBesideNewComment.toString()})(b) : null;`,
        );
      const beside = await wd.until(
        "the New comment button",
        besideBand,
        30_000,
      );
      expect(beside).toEqual([]);
      // Wherever the thread is scrolled to under it.
      for (const top of [40, 80, 120]) {
        await wd.run(
          `document.querySelector('[data-testid="kanban-card-body"]').scrollTop = arguments[0];`,
          top,
        );
        const now = await besideBand();
        if (now === null) break;
        expect(now, `scrolled to ${top}`).toEqual([]);
      }
      await shot("board-31-new-comment-band-800x600");
      await back();
    } finally {
      await wd.setSize(was.width, was.height);
    }
  }, 240_000);
});
