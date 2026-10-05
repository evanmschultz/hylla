import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { workWrite, workWrites } from "../e2e/work-writes";
import { WebDriver } from "./webdriver";

/**
 * THE BOARD ON THE REAL DESKTOP APP: a question in the bell opens its card
 * in the board's own place (DL-460), the bell row leaves once opened or
 * answered, a card asking something new wears a bubble until opened, and
 * card text shows as Markdown (DL-464).
 *
 * Opt-in, as every test that opens a window is: it needs a desktop built
 * with the `wdio` feature, running in the background on a data dir of its
 * own (`lanes.py app <job> --wdio`). Without that it reports SKIP. Run it
 * between `lanes.py focus-check <job>` calls: a test build never comes to
 * the front.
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
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `Real app ${what}`,
      body,
    }) as { node_id: string };
    const asked = workWrite("hylla_question_ask", {
      card_id: key,
      author: ORCH,
      title: question,
      body: "Asked by the real-app board test.",
    }) as { node_id: string };
    return { key, cardId: card.node_id, questionId: asked.node_id };
  }

  /** The bell's question rows, by their words. */
  const bellRows = () =>
    wd.run<string[]>(
      `return [...document.querySelectorAll('[role="dialog"] button')]
         .map((b) => b.textContent ?? "")
         .filter((t) => t.includes("board question"));`,
    );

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

  /** Shows the board where it lives, as a person would: its sidebar, its tab. */
  async function showBoard(): Promise<void> {
    if (await wd.find("[data-board-page]")) return;
    const rail = await wd.find('button[aria-label="Show Hylla"]');
    if (rail) await wd.click(rail);
    const tab = await wd.until("the Board tab", () =>
      wd
        .run<boolean>(
          `const tab = [...document.querySelectorAll("button")]
             .find((b) => (b.textContent ?? "").trim() === "Board");
           tab?.setAttribute("data-realapp-board-tab", "");
           return tab !== undefined;`,
        )
        .then((found) => (found ? wd.find("[data-realapp-board-tab]") : null)),
    );
    if (!(await wd.find("[data-board-page]"))) await wd.click(tab);
    await wd.until("the board in the page", () => wd.find("[data-board-page]"));
  }

  afterAll(async () => {
    await wd?.close();
  });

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

  it("opens a bell question in the board's place, takes the row out, and Back returns", async () => {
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
      `const h = document.querySelector('[data-testid="kanban-card-detail"] [data-question-id] > h4');
       return h?.textContent ?? "";`,
    );
    expect(words).toBe(`${PAD} by 16px?`);
    // Where the card puts focus once it has settled: the question's box.
    await wd.until("focus in the answer box", async () =>
      (await wd.run<string | null>(
        `return document.activeElement?.closest('[data-question-id]')?.getAttribute("data-question-id") ?? null;`,
      )) === q.questionId
        ? true
        : null,
    );
    await shot("board-2-card-from-bell");
    // The body starts at `##`: it is placed by its own top heading, so `Why`
    // sits one level under the card's title, never two, and reads smaller.
    await wd.click(
      await wd.until("About this card", () =>
        wd.find('[data-testid="kanban-card-detail"] details summary'),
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
        `const b = document.querySelector('[data-board-card-id="${q.cardId}"]');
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
    workWrite("hylla_question_answer", {
      question_id: other.questionId,
      author: "developer",
      body: "Yes, on the phone.",
    });
    await wd.until(
      "the answered row gone",
      async () =>
        (await rowsInBell()).some((r) => r.includes(ELSEWHERE)) ? null : true,
      30_000,
    );
  }, 120_000);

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
    await wd.click(
      await wd.until("About this card", () =>
        wd.find('[data-testid="kanban-card-detail"] details summary'),
      ),
    );
    await wd.until("the comment rendered", () =>
      wd.find('[data-card-text="rendered"] em'),
    );
    // The card's title stays the top heading: the text's `#` sits one level
    // under it, and reads smaller.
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
    const raw = await wd.until("the comment's Raw", () =>
      wd
        .run<boolean>(
          `const sw = [...document.querySelectorAll("fieldset[data-markdown-view]")]
           .find((f) => f.querySelector("legend")?.textContent === "Show comment by builder as");
         sw?.querySelectorAll("button")[1]?.setAttribute("data-realapp-raw", "");
         return sw !== undefined;`,
        )
        .then((found) => (found ? wd.find("[data-realapp-raw]") : null)),
    );
    await wd.click(raw);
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

  /**
   * DL-495 item 6: the header and the line it folds to are one element. Its
   * up arrow folds it at once and its down arrow opens it. DL-497: the card
   * has one Send.
   */
  it("folds the header at its arrow and opens it again, one element, with one Send", async () => {
    await showBoard();
    const q = mint("header", "Plain text.", "Fold the header?");
    const opener = await wd.until(
      "the card",
      () => wd.find(`[data-board-card-id="${q.cardId}"]`),
      30_000,
    );
    await wd.click(opener);
    const box = await wd.until("the answer box", () =>
      wd.find('[data-testid="kanban-answer-form"] textarea'),
    );
    await wd.type(box, "Half typed");
    const state = () =>
      wd.run<{
        head: string | null;
        arrow: string | null;
        titles: number;
        bars: number;
        sends: number;
        typing: boolean;
        headerPx: number;
      }>(
        `const d = document.querySelector('[data-testid="kanban-card-detail"]');
         const header = d?.querySelector('[data-slot="card-header"]');
         const title = d?.querySelector('[data-slot="card-title"]')?.textContent ?? "";
         return {
           head: d?.getAttribute("data-card-head") ?? null,
           arrow: d?.querySelector('[data-testid="kanban-card-head-toggle"]')?.getAttribute("aria-label") ?? null,
           titles: [...(d?.querySelectorAll("*") ?? [])].filter((el) => el.children.length === 0 && el.textContent === title).length,
           bars: d?.querySelectorAll('[data-testid="kanban-card-head-bar"]').length ?? -1,
           sends: [...(d?.querySelectorAll("button") ?? [])].filter((b) => /send/i.test(b.textContent ?? "")).length,
           typing: document.activeElement?.tagName === "TEXTAREA",
           headerPx: header?.getBoundingClientRect().height ?? -1,
         };`,
      );
    const open = await state();
    expect(open).toMatchObject({
      head: "shown",
      arrow: "Hide header",
      titles: 1,
      bars: 0,
      sends: 1,
      typing: true,
    });
    await shot("board-10-header-open");

    await wd.click(
      await wd.until("the up arrow", () =>
        wd.find('[data-testid="kanban-card-head-toggle"]'),
      ),
    );
    const folded = await wd.until("the header folded", async () => {
      const s = await state();
      return s.head === "hidden" ? s : null;
    });
    // Focus is not read after a press here: the in-app driver's click calls
    // `focus()` on what it clicks, which a person's press never does. The
    // browser tiers press with a real pointer and read it.
    expect(folded).toMatchObject({
      arrow: "Show header",
      titles: 1,
      bars: 0,
    });
    expect(folded.headerPx).toBeLessThan(open.headerPx);
    expect(folded.headerPx).toBeGreaterThanOrEqual(44);
    await shot("board-11-header-folded");

    await wd.click(
      await wd.until("the down arrow", () =>
        wd.find('[data-testid="kanban-card-head-toggle"]'),
      ),
    );
    const reopened = await wd.until("the header open again", async () => {
      const s = await state();
      return s.head === "shown" ? s : null;
    });
    expect(reopened).toMatchObject({ arrow: "Hide header", titles: 1 });
    await shot("board-12-header-reopened");
    await wd.click(
      await wd.until("Back", () => wd.find('[data-testid="kanban-card-back"]')),
    );
  }, 120_000);

  it("sends a typed answer with one press of Send, and it is on the board once", async () => {
    await showBoard();
    const q = mint("send", "Plain text.", "Send it with one press?");
    const TYPED = `One press sends it ${stamp}.`;
    const opener = await wd.until(
      "the card",
      () => wd.find(`[data-board-card-id="${q.cardId}"]`),
      30_000,
    );
    await wd.click(opener);
    const box = await wd.until("the answer box", () =>
      wd.find('[data-testid="kanban-answer-form"] textarea'),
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
    const send = await wd.until("Send answer", () =>
      wd.find('[data-testid="kanban-answer-form"] button[type="submit"]'),
    );
    await wd.click(send);
    const said = await wd.until("the sent line", () =>
      wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-answer-sent"]')?.textContent ?? null;`,
      ),
    );
    expect(said).toBe("Sent. Your answer is on the board.");
    await shot("board-9-sent");
    // On the board as the orchestrator reads it: once, with every word.
    const board = workWrite("hylla_board_get", {}) as {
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
});
