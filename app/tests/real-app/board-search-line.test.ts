import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

/**
 * THE BOARD SEARCH'S LINE ON THE REAL DESKTOP APP, the board in the Hylla
 * sidebar: while the person searches by meaning, one line under the count
 * says what that search has to say, and no card ever moves or is covered for
 * it.
 *
 * - A card's place and the line's box never change while news comes and
 *   goes, the words emptied and typed again between.
 * - The line's words are whole on one line, in the window at 800x600 and at
 *   520x420.
 * - Details opens a dialog with the reason; Escape gives focus back to
 *   Details; Try again makes meaning search ready.
 *
 * Opt-in, as every test that opens a window is. It needs a desktop built with
 * the `wdio` feature, in the background on a data dir of its own. This test
 * serves the meaning model itself, on loopback, and takes it down and up. The
 * app resolves models from what was declared when it started, so the model is
 * declared first (`HYLLA_REALAPP_PHASE=declare`) and the app started again
 * before the rest (`HYLLA_REALAPP_PHASE=line`).
 *
 *   HYLLA_REALAPP_WEBDRIVER   the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_EMBED_PORT  a free loopback port for the model, the same in
 *                             both phases
 *   HYLLA_REALAPP_WORK_DB     the app's work.db: the test takes the meaning
 *                             index away and makes the file unwritable, so
 *                             getting ready fails for a reason Try again
 *                             can clear
 *   HYLLA_REALAPP_PHASE       declare | line
 *   HYLLA_REALAPP_SHOTS       where screenshots go (optional; read them)
 *
 * Without them it reports SKIP, never PASS.
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const EMBED_PORT = Number(process.env.HYLLA_REALAPP_EMBED_PORT);
const WORK_DB = process.env.HYLLA_REALAPP_WORK_DB;
const PHASE = process.env.HYLLA_REALAPP_PHASE;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

const MODEL = "embed_board";
const PROVIDER = "loopback";
const DIM = 8;

/** One card holds this word; by words and by meaning alike it is found alone. */
const ONE = "kestrel";
const OTHERS = 6;

/** The window sizes judged: a side panel's window, and a small one. */
const SIZES = [
  { width: 800, height: 600 },
  { width: 520, height: 420 },
] as const;

/** A loopback embeddings route that answers until it is taken down. */
interface Model {
  down: boolean;
  close: () => Promise<void>;
}

async function serveModel(port: number): Promise<Model> {
  const model = { down: false } as Model;
  const server: Server = createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on("data", (c: Buffer) => chunks.push(c));
    req.on("end", () => {
      const reply = (status: number, body: unknown) => {
        res.writeHead(status, { "content-type": "application/json" });
        res.end(JSON.stringify(body));
      };
      if (req.method !== "POST" || req.url !== "/v1/embeddings") {
        reply(404, { error: { message: "POST /v1/embeddings only" } });
        return;
      }
      if (model.down) {
        reply(503, { error: { message: "the embedding service is down" } });
        return;
      }
      const input = (
        JSON.parse(Buffer.concat(chunks).toString("utf8")) as {
          input: string | string[];
        }
      ).input;
      const texts = Array.isArray(input) ? input : [input];
      // Near the search for ONE only where ONE is in the text.
      reply(200, {
        object: "list",
        data: texts.map((text, index) => ({
          object: "embedding",
          index,
          embedding: Array.from({ length: DIM }, (_, i) =>
            i === 0
              ? text.toLowerCase().includes(ONE)
                ? 1
                : 0
              : i === 1
                ? 1
                : 0,
          ),
        })),
      });
    });
  });
  await new Promise<void>((done) => server.listen(port, "127.0.0.1", done));
  model.close = () =>
    new Promise((done) => {
      server.closeAllConnections();
      server.close(() => done());
    });
  return model;
}

/**
 * Where the one card shown sits, the line's box, and what is wrong: a card
 * covered at its middle or meeting the line, or the line's words on more
 * than one line or outside the line or any box that clips it.
 */
const LOOK = `
  const SLACK = 0.5;
  const wrong = [];
  const line = document.querySelector('[data-testid="kanban-search-line"]');
  if (line === null) return { card: null, line: null, wrong: ["no line"] };
  const l = line.getBoundingClientRect();
  // The board panel scrolls inside itself: places are read in its content,
  // so a scroll is never taken for a move.
  let port = line.parentElement;
  while (port !== null && !["auto", "scroll"].includes(getComputedStyle(port).overflowY)) port = port.parentElement;
  const shift = port === null ? scrollY : port.scrollTop;
  const view = port === null ? { top: 0, bottom: innerHeight } : port.getBoundingClientRect();
  const cards = [...document.querySelectorAll("[data-column] [data-board-card-id]")];
  for (const card of cards) {
    const r = card.getBoundingClientRect();
    const mid = r.top + r.height / 2;
    // Only where it can be seen: out of the panel's view, it is scrolled to.
    if (mid <= Math.max(0, view.top) || mid >= Math.min(innerHeight, view.bottom)) continue;
    const at = document.elementFromPoint(r.left + r.width / 2, mid);
    if (at !== null && !card.contains(at))
      wrong.push(card.getAttribute("data-board-card-id") + " is covered by " + at.outerHTML.slice(0, 80));
    if (r.top < l.bottom - SLACK && r.bottom > l.top + SLACK)
      wrong.push(card.getAttribute("data-board-card-id") + " meets the line");
  }
  const clips = [];
  for (let a = line.parentElement; a !== null; a = a.parentElement)
    if (getComputedStyle(a).overflowX !== "visible") clips.push(a.getBoundingClientRect());
  const walk = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
  for (let t = walk.nextNode(); t !== null; t = walk.nextNode()) {
    const words = (t.textContent || "").trim();
    if (words === "") continue;
    const range = document.createRange();
    range.selectNodeContents(t);
    const rects = [...range.getClientRects()].filter((r) => r.width > 0);
    if (new Set(rects.map((r) => Math.round(r.top))).size > 1)
      wrong.push('"' + words + '" takes more than one line');
    for (const r of rects) {
      if (r.left < l.left - SLACK || r.right > l.right + SLACK || r.top < l.top - SLACK || r.bottom > l.bottom + SLACK)
        wrong.push('"' + words + '" is outside the line');
      for (const b of clips)
        if (r.left < b.left - SLACK || r.right > b.right + SLACK)
          wrong.push('"' + words + '" is cut by a box that clips it');
    }
  }
  const first = cards[0] ? cards[0].getBoundingClientRect() : null;
  return {
    card: first === null ? null : Math.round(first.x) + "," + Math.round(first.y + shift),
    line: [l.x, l.y + shift, l.width, l.height].map(Math.round).join(","),
    wrong,
  };
`;

interface Look {
  card: string | null;
  line: string | null;
  wrong: string[];
}

describe.skipIf(
  WEBDRIVER === undefined ||
    !Number.isInteger(EMBED_PORT) ||
    WORK_DB === undefined,
)("the board search's line on the real desktop app", () => {
  let wd: WebDriver;
  let model: Model;

  async function shot(name: string): Promise<void> {
    if (!SHOTS) return;
    await wd.runAsync(
      `const done = arguments[arguments.length - 1];
       requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done, 300)));`,
    );
    mkdirSync(SHOTS, { recursive: true });
    writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
  }

  async function ok(cmd: string, args: Record<string, unknown> = {}) {
    const got = await wd.invoke(cmd, args);
    if (!("ok" in got)) throw new Error(`${cmd}: ${JSON.stringify(got.err)}`);
    return got.ok;
  }

  const text = (testid: string) =>
    wd.run<string | null>(
      `return document.querySelector('[data-testid="${testid}"]')?.textContent ?? null;`,
    );

  /** Waits until `testid` says `words`; `null` waits for it to be gone. */
  const says = (testid: string, words: string | null, ms = 30_000) =>
    wd.until(
      `${testid} saying ${JSON.stringify(words)}`,
      async () => ((await text(testid)) === words ? true : null),
      ms,
    );

  /** Empties the search box and types `words` again. */
  async function retype(words: string): Promise<void> {
    const box = await wd.until("the search box", () =>
      wd.find('[data-testid="kanban-search"]'),
    );
    await wd.clear(box);
    await wd.type(box, words);
  }

  /**
   * Waits until a new window size is laid out: the app's panels take their
   * widths a few frames after the window does, so a place read before then is
   * a move nobody made. Settled is the card and the line where they were a
   * moment before.
   */
  async function settled(at: string): Promise<void> {
    let last: string | null = null;
    await wd.until(`${at}: the window laid out`, async () => {
      await wd.runAsync(
        `const done = arguments[arguments.length - 1];
         requestAnimationFrame(() => requestAnimationFrame(() => done()));`,
      );
      const now = await wd.run<Look>(LOOK);
      const place = `${now.card} ${now.line}`;
      const same = place === last;
      last = place;
      return same ? true : null;
    });
  }

  const focused = () =>
    wd.run<string | null>(
      `const a = document.activeElement;
       return a === null ? null : a.getAttribute("data-testid") ?? a.tagName;`,
    );

  beforeAll(async () => {
    model = await serveModel(EMBED_PORT);
    wd = await WebDriver.open(WEBDRIVER as string);
    await wd.until("the IPC bridge in the page", async () =>
      (await wd.run<boolean>(
        "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
      ))
        ? true
        : null,
    );
  });
  afterAll(async () => {
    if (WORK_DB !== undefined) chmodSync(WORK_DB, 0o644);
    await wd?.close();
    await model?.close();
  });

  it.runIf(PHASE === "declare")(
    "declares the loopback meaning model and the board's cards",
    async () => {
      await ok("hylla_provider_settings_upsert", {
        setting: {
          provider_id: PROVIDER,
          setting: {
            base_url: `http://127.0.0.1:${EMBED_PORT}/v1`,
            auth_mode: "none",
            timeout_ms: 5000,
            connect_timeout_ms: 2000,
          },
        },
        createOnly: null,
      });
      await ok("hylla_model_settings_upsert", {
        setting: {
          algo_id: MODEL,
          setting: {
            model: `${PROVIDER}/fixture`,
            embedding_dim: DIM,
            max_input_tokens: 8191,
            tokenizer: "cl100k_base",
          },
        },
        createOnly: null,
      });
      const board = (await ok("hylla_kanban_board")) as {
        columns: { name: string }[];
        recipients_default?: string[];
      };
      const column = board.columns[0]?.name;
      expect(column).toBeDefined();
      const stamp = Date.now().toString(36);
      for (const [key, title] of [
        [`line-one-${stamp}`, `A ${ONE} over the field`],
        ...Array.from({ length: OTHERS }, (_, i) => [
          `line-other-${i}-${stamp}`,
          `Fern survey ${i + 1}`,
        ]),
      ])
        await ok("hylla_card_create", {
          request: {
            key,
            title,
            body: `Made for the search line: ${title}.`,
            column,
            to: board.recipients_default ?? [],
          },
        });
    },
  );

  it.runIf(PHASE === "line")(
    "keeps every card in its place and uncovered as the line's news comes and goes, and Details, Escape and Try again work",
    async () => {
      const wrong: string[] = [];
      // Meaning on, as Settings turns it on, with the model up.
      model.down = false;
      await ok("hylla_board_search_settings_set", {
        settings: {
          embeddings: true,
          embedding_model: MODEL,
          similarity_threshold: 0.9,
          keyword_weight: 1,
          vector_weight: 1,
          search_deadline_ms: 10_000,
        },
      });

      // The board where it lives: the Hylla sidebar's Board tab.
      await wd.setSize(SIZES[0].width, SIZES[0].height);
      if (!(await wd.find("[data-board-page]"))) {
        await wd.click(await wd.hyllaTab("Board"));
        await wd.until("the board", () => wd.find("[data-board-page]"));
      }
      const back = await wd.find('[data-testid="kanban-card-back"]');
      if (back) await wd.click(back);
      await wd.until("the board's search, or its magnifier", async () => {
        if (await wd.find('[data-testid="kanban-search"]')) return true;
        const open = await wd.find('[data-testid="kanban-search-open"]');
        if (open === null) return null;
        await wd.click(open);
        return true;
      });
      // Search by meaning, chosen as a person chooses it.
      if ((await wd.find('[data-testid="kanban-search-mode"]')) === null)
        await wd.click(
          (await wd.find('[data-testid="kanban-filters-toggle"]')) as string,
        );
      await wd.click(
        await wd.until("the Search by control", () =>
          wd.find('[data-testid="kanban-search-mode"]'),
        ),
      );
      await wd.click(
        await wd.until("the Meaning option", async () =>
          (await wd.run<boolean>(
            `const o = [...document.querySelectorAll('[role="option"]')]
               .find((o) => (o.textContent ?? "").trim() === "Meaning");
             o?.setAttribute("data-realapp-mode", "");
             return o !== undefined;`,
          ))
            ? wd.find("[data-realapp-mode]")
            : null,
        ),
      );
      // Folded again, as the person leaves it.
      await wd.until("the options folded", async () => {
        const shown = await wd.run<boolean>(
          `const s = document.querySelector('[data-testid="kanban-sort"]');
           return s !== null && s.getClientRects().length > 0;`,
        );
        if (!shown) return true;
        await wd.click(
          (await wd.find('[data-testid="kanban-filters-toggle"]')) as string,
        );
        return null;
      });
      await wd.until("the line kept", () =>
        wd.find('[data-testid="kanban-search-line"]'),
      );

      const answered = async () => {
        await wd.until("the answer", async () => {
          const count = await text("kanban-shown");
          const n = await wd.run<number>(
            `return document.querySelectorAll("[data-column] [data-board-card-id]").length;`,
          );
          return count?.startsWith("1 of ") &&
            n === 1 &&
            (await text("kanban-search-status")) === "" &&
            (await wd.find('[data-testid="kanban-search-error"]')) === null &&
            (await wd.find('[data-testid="kanban-search-meaning-failed"]')) ===
              null
            ? true
            : null;
        });
      };

      for (const size of SIZES) {
        const at = `${size.width}x${size.height}`;
        await wd.setSize(size.width, size.height);
        model.down = false;
        await retype(ONE);
        await answered();
        await settled(at);
        const before = await wd.run<Look>(LOOK);
        wrong.push(...before.wrong.map((w) => `${at}, answered: ${w}`));
        expect(before.card, `${at}: the card is drawn`).not.toBeNull();
        await shot(`line-answered-${at}`);
        const still = async (step: string) => {
          const now = await wd.run<Look>(LOOK);
          wrong.push(...now.wrong.map((w) => `${at}, ${step}: ${w}`));
          if (now.card !== before.card || now.line !== before.line)
            wrong.push(
              `${at}, ${step}: card ${now.card} line ${now.line}, was card ${before.card} line ${before.line}`,
            );
        };

        // The model down: the search fails, said short on the line.
        model.down = true;
        await retype(ONE);
        await says("kanban-search-error", "Search failed.");
        await still("failed");
        await shot(`line-failed-${at}`);
        // Details: the plain words and why, in a dialog.
        await wd.click(
          (await wd.find(
            '[data-testid="kanban-search-details-open"]',
          )) as string,
        );
        await wd.until("the dialog", () =>
          wd.find('[data-testid="kanban-search-details"]'),
        );
        expect(await text("kanban-search-details")).toContain(
          "The search could not finish. Cards that hold your words still show.",
        );
        expect(await text("kanban-search-details-why")).toBe(
          "Why: The meaning model did not answer, or could not be used.",
        );
        await shot(`line-details-${at}`);
        await wd.press("");
        await wd.until("the dialog closed", async () =>
          (await wd.find('[data-testid="kanban-search-details"]')) === null
            ? true
            : null,
        );
        expect(await focused(), `${at}: focus back on Details`).toBe(
          "kanban-search-details-open",
        );
        await still("details closed");

        // The model back: the news goes.
        model.down = false;
        await retype(ONE);
        await answered();
        await still("answered again");
      }

      // Getting ready, failing to, and Try again, at the side panel's size.
      await wd.setSize(SIZES[0].width, SIZES[0].height);
      await retype(ONE);
      await answered();
      await settled("back at the side panel's size");
      const before = await wd.run<Look>(LOOK);
      const still = async (step: string) => {
        const now = await wd.run<Look>(LOOK);
        wrong.push(...now.wrong.map((w) => `${step}: ${w}`));
        if (now.card !== before.card || now.line !== before.line)
          wrong.push(
            `${step}: card ${now.card} line ${now.line}, was card ${before.card} line ${before.line}`,
          );
      };
      // The index taken away, and work.db unwritable to any new handle: the
      // host's try to make it again fails.
      const db = new DatabaseSync(WORK_DB as string);
      try {
        db.exec("PRAGMA busy_timeout = 5000; DROP TABLE node_embeddings");
      } finally {
        db.close();
      }
      chmodSync(WORK_DB as string, 0o444);
      try {
        await retype(ONE);
        await says("kanban-search-meaning-failed", "Not ready.", 60_000);
        await still("not ready");
        await shot("line-not-ready");
        await wd.click(
          (await wd.find(
            '[data-testid="kanban-search-details-open"]',
          )) as string,
        );
        await wd.until("the dialog", () =>
          wd.find('[data-testid="kanban-search-details"]'),
        );
        expect(await text("kanban-search-details")).toContain(
          "Search by meaning could not get ready.",
        );
        expect(await text("kanban-search-details-why")).toMatch(/^Why: /);
        await shot("line-not-ready-details");
      } finally {
        chmodSync(WORK_DB as string, 0o644);
      }
      // Try again: the dialog closes, focus goes to the search box, and
      // meaning search gets ready.
      await wd.click(
        (await wd.find(
          '[data-testid="kanban-search-meaning-retry"]',
        )) as string,
      );
      await wd.until("the dialog closed", async () =>
        (await wd.find('[data-testid="kanban-search-details"]')) === null
          ? true
          : null,
      );
      expect(await focused()).toBe("kanban-search");
      await answered();
      await still("ready after Try again");
      await shot("line-ready-again");

      expect(wrong, "moved, covered or cut").toEqual([]);
    },
    300_000,
  );
});
