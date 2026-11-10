import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { deflateSync } from "node:zlib";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { cliEnv, serveFolder, workWrite } from "../e2e/work-writes";
import { decodePng, type Pixels } from "./png";
import { WebDriver } from "./webdriver";

/**
 * WHAT A COMMENT BOX SAYS WHEN THE BOARD WILL NOT KEEP ITS DRAFT, ON THE REAL
 * DESKTOP APP (card comment-body-no-cap-2026-11-01). Three states, each seen
 * and pictured, because a refusal said in the wrong words, or said beside a
 * deletion, misleads the person about where their words are:
 *
 *   - a card deleted from outside under a draft: a calm status, never an
 *     error, the words kept and Send's held line saying why;
 *   - a run's card, which carries no board column, so the board refuses its
 *     draft: an alert in plain words, the board's own words shut behind
 *     "Show the detail", the words kept, and no save tried again, since no
 *     retry can change a refusal;
 *   - an ordinary board card: none of those notices.
 *
 * The run's card is seeded in the app's `work.db` before it starts, by
 * `real_app_draft_refusal_said_on_the_real_desktop` in
 * `src-tauri/tests/real_app_board_specs.rs`, as a run's projection writes it.
 * Run alone on a lane app, that case fails naming the missing seed.
 *
 * Opt-in, as every test that opens a window is (`drafts.test.ts` says how):
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_DATA_DIR   the app's HYLLA_DATA_DIR
 *   HYLLA_REALAPP_CLI        the `hylla` binary built from the same tree
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
const CLI = process.env.HYLLA_REALAPP_CLI;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const declared =
  WEBDRIVER !== undefined && DATA !== undefined && CLI !== undefined;

const ORCH = "realapp-orchestrator";

/** The seeded run's step, as `real_app_board_specs.rs` names it. */
const RUN_STEP = "draft-refusal-step";

const COMMENT_FORM = '[data-testid="kanban-comment-form"]';
const COMMENT_BOX = `${COMMENT_FORM} textarea`;
const DETAIL = '[data-testid="kanban-card-detail"]';

/**
 * Longer than the box's save debounce (`SAVE_AFTER_MS`, 600 ms, in
 * `boardDraft.tsx`), so a change's save has been sent by then.
 */
const SAVE_AFTER_WITH_ROOM_MS = 1000;

/**
 * Longer than the wait before an unreached save is tried again
 * (`RETRY_AFTER_MS`, 3 s, in `boardDraft.tsx`), with room: a retry would be
 * sent inside it.
 */
const PAST_A_RETRY_MS = 4500;

function settingsSet(key: string, value: unknown): void {
  const set = spawnSync(
    CLI as string,
    ["settings", "set", key, JSON.stringify(value)],
    { env: cliEnv(), cwd: serveFolder(), encoding: "utf8", timeout: 60_000 },
  );
  if (set.status !== 0)
    throw new Error(`settings set ${key}: ${set.stderr ?? ""}`);
}

// A PNG writer for the card's own picture. The WebDriver build's element
// screenshot on macOS returns the whole window, so the card area is cut from
// the window's picture here.
const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Buffer): number {
  let c = 0xffffffff;
  for (let i = 0; i < bytes.length; i++)
    c = CRC_TABLE[(c ^ bytes[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type: string, body: Buffer): Buffer {
  const length = Buffer.alloc(4);
  length.writeUInt32BE(body.length);
  const typed = Buffer.concat([Buffer.from(type, "ascii"), body]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(typed));
  return Buffer.concat([length, typed, crc]);
}

function encodePng(px: Pixels): Buffer {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(px.width, 0);
  header.writeUInt32BE(px.height, 4);
  header[8] = 8; // bits per channel
  header[9] = 6; // RGBA
  const stride = px.width * 4;
  const raw = Buffer.alloc((stride + 1) * px.height);
  for (let y = 0; y < px.height; y++) {
    // Each row's filter byte stays 0: no filter.
    const row = px.rgba.subarray(y * stride, (y + 1) * stride);
    raw.set(row, y * (stride + 1) + 1);
  }
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    pngChunk("IHDR", header),
    pngChunk("IDAT", deflateSync(raw)),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

type Rect = { left: number; top: number; width: number; height: number };

/** `rect` in CSS px, cut from `px` drawn at `scale` device px a CSS px. */
function crop(px: Pixels, rect: Rect, scale: number): Pixels {
  const x0 = Math.max(0, Math.floor(rect.left * scale));
  const y0 = Math.max(0, Math.floor(rect.top * scale));
  const x1 = Math.min(px.width, Math.ceil((rect.left + rect.width) * scale));
  const y1 = Math.min(px.height, Math.ceil((rect.top + rect.height) * scale));
  if (x1 <= x0 || y1 <= y0)
    throw new Error(`nothing to cut at ${JSON.stringify(rect)} x${scale}`);
  const width = x1 - x0;
  const height = y1 - y0;
  const rgba = new Uint8Array(width * height * 4);
  for (let y = 0; y < height; y++) {
    const from = ((y0 + y) * px.width + x0) * 4;
    rgba.set(px.rgba.subarray(from, from + width * 4), y * width * 4);
  }
  return { width, height, rgba };
}

describe.skipIf(!declared)("a draft the board will not keep", () => {
  let wd: WebDriver;
  let reports = "";
  let n = 0;
  const stamp = Date.now().toString(36);

  /**
   * The whole window as `<name>.png` and, when `area` is drawn, that part
   * of it as `<name>-card.png`: the notice read at a size a person reads it.
   */
  async function shot(name: string, area = DETAIL): Promise<void> {
    if (!SHOTS) return;
    mkdirSync(SHOTS, { recursive: true });
    const whole = await wd.screenshot();
    writeFileSync(path.join(SHOTS, `${name}.png`), whole);
    const at = await wd.run<(Rect & { inner: number }) | null>(
      `const e = document.querySelector(arguments[0]);
       if (e === null) return null;
       const r = e.getBoundingClientRect();
       return { left: r.left, top: r.top, width: r.width, height: r.height, inner: window.innerWidth };`,
      area,
    );
    if (at === null) return;
    const px = decodePng(whole);
    writeFileSync(
      path.join(SHOTS, `${name}-card.png`),
      encodePng(crop(px, at, px.width / at.inner)),
    );
  }

  /**
   * Ends every entrance on the page once `css` is drawn: a parked window
   * stops animating, so a fade-in stays part way and a picture shows the page
   * through it.
   */
  const settle = (css: string) =>
    wd.until(`${css} settled`, () =>
      wd.run<boolean | null>(
        `if (document.querySelector(arguments[0]) === null) return null;
         for (const a of document.getAnimations())
           if (a.effect?.getComputedTiming().iterations !== Infinity) a.finish();
         return true;`,
        css,
      ),
    );

  /** The text of the first element `css` matches, or null. */
  const text = (css: string) =>
    wd.run<string | null>(
      `return document.querySelector(arguments[0])?.textContent ?? null;`,
      css,
    );

  /** How many elements `css` matches. */
  const count = (css: string) =>
    wd.run<number>(
      `return document.querySelectorAll(arguments[0]).length;`,
      css,
    );

  /** What the comment box holds. */
  const commentBox = () =>
    wd.run<string | null>(
      `return document.querySelector(arguments[0])?.value ?? null;`,
      COMMENT_BOX,
    );

  /** The board's copy of the comment draft on `card`, or null. */
  async function commentDraft(card: string): Promise<{ text: string } | null> {
    const got = await wd.invoke("hylla_draft_get", {
      request: { card_id: card },
    });
    if ("err" in got)
      throw new Error(`hylla_draft_get: ${JSON.stringify(got.err)}`);
    return got.ok as { text: string } | null;
  }

  /**
   * A click by AppKit's own mouse on the first element `css` matches whose
   * words are `words`, when given: a dialog's button acts on the press,
   * which a WebDriver click never sends.
   */
  async function clickWords(css: string, words?: string): Promise<void> {
    const at = await wd.until(`${css} “${words ?? ""}”`, () =>
      wd.run<{ x: number; y: number; dpr: number } | null>(
        `const e = [...document.querySelectorAll(arguments[0])]
           .find((e) => arguments[1] === null || (e.textContent ?? "").trim() === arguments[1]);
         if (!e) return null;
         e.scrollIntoView({ block: "nearest" });
         const r = e.getBoundingClientRect();
         if (r.width === 0) return null;
         return { x: r.left + r.width / 2, y: r.top + r.height / 2, dpr: window.devicePixelRatio };`,
        css,
        words ?? null,
      ),
    );
    await wd.nativeClickAt(path.join(reports, `mouse-${n++}.json`), at);
  }

  async function showBoard(): Promise<void> {
    const back = await wd.find('[data-testid="kanban-card-back"]');
    if (back) await wd.click(back);
    if (await wd.find("[data-board-page]")) return;
    await wd.click(await wd.hyllaTab("Board"));
    await wd.until("the board in the page", () => wd.find("[data-board-page]"));
  }

  /** Opens the card `button` on the board names, then its comment box. */
  async function openComment(button: string, what: string): Promise<void> {
    await showBoard();
    await wd.run(
      `document.querySelector(arguments[0])?.scrollIntoView({ block: "center", inline: "center" }); return true;`,
      button,
    );
    await wd.click(await wd.until(what, () => wd.find(button)));
    const fold = `${DETAIL} ${COMMENT_FORM} [data-testid="composer-fold"]`;
    const folded = await wd.until("the comment box's fold", () =>
      wd.find(fold),
    );
    if (
      (await wd.run<string | null>(
        `return document.querySelector(arguments[0])?.getAttribute("aria-expanded") ?? null;`,
        fold,
      )) === "false"
    )
      await wd.click(folded);
    await wd.until("the comment box open", () => wd.find(COMMENT_BOX));
  }

  /** Types `words` at the end of the comment box. */
  async function typeInBox(words: string): Promise<void> {
    await wd.type(
      await wd.until("the comment box", () => wd.find(COMMENT_BOX)),
      words,
    );
  }

  /** A card on the board, minted by the orchestrator; its node id. */
  function mint(key: string, title: string): string {
    return (
      workWrite("hylla_card_create", {
        card_id: key,
        author: ORCH,
        column: "backlog",
        title,
        body: "Minted by draft-refused.test.ts.",
      }) as { node_id: string }
    ).node_id;
  }

  /**
   * Draft saves the page sent since the last `resetSaves`, read off the
   * IPC's own requests: a refusal's no-retry is a count that stays put, and
   * no notice on screen can show that, since a refusal hides the "not
   * reached" line by design. Bodies that name another card are left out.
   */
  const saves = (card: string) =>
    wd.run<number>(
      `return (window.__draftRefusedSaves ?? [])
         .filter((b) => b === null || b.includes(arguments[0])).length;`,
      card,
    );
  const resetSaves = () =>
    wd.run<boolean>(`window.__draftRefusedSaves = []; return true;`);

  beforeAll(async () => {
    process.env.HYLLA_WORK_DB = path.join(DATA as string, "work.db");
    process.env.HYLLA_E2E_HYLLA_BIN = CLI;
    // In the app's own throwaway data dir, so nothing is left behind.
    reports = path.join(DATA as string, "draft-refused-native");
    mkdirSync(reports, { recursive: true });
    settingsSet("board.recipients", { default: [ORCH] });
    wd = await WebDriver.open(WEBDRIVER as string);
    await wd.until("the IPC bridge in the page", async () =>
      (await wd.run<boolean>(
        "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
      ))
        ? true
        : null,
    );
    // Tauri's invoke cannot be wrapped (defined non-writable), but it sends
    // each command through the page's `fetch` to `ipc://localhost/<cmd>`,
    // looked up at each call. A body the counter cannot read counts as null,
    // so it is counted for every card rather than missed.
    await wd.run(
      `if (window.__draftRefusedWrapped !== true) {
         window.__draftRefusedWrapped = true;
         window.__draftRefusedSaves = [];
         const real = window.fetch;
         window.fetch = function (input, init) {
           const url = typeof input === "string" ? input : (input?.url ?? String(input));
           if (url.includes("hylla_draft_save")) {
             const body = init?.body;
             window.__draftRefusedSaves.push(typeof body === "string" ? body : null);
           }
           return real.apply(this, arguments);
         };
       }
       return true;`,
    );
  }, 120_000);

  afterAll(async () => {
    await wd?.close();
  });

  it("a card deleted from outside under a draft is said calmly, the words kept", async () => {
    const key = `realapp-draftref-gone-${stamp}`;
    const card = mint(key, `A card deleted under a draft ${stamp}`);
    await openComment(
      `[data-board-card-id="${card}"]`,
      "the card on the board",
    );
    const MINE = `Words for a card about to go ${stamp}`;
    await typeInBox(MINE);
    await wd.until("the draft on the board", async () =>
      (await commentDraft(card))?.text === MINE ? true : null,
    );

    // Deleted by the orchestrator, as an agent deletes a card, not on screen.
    const read = workWrite("hylla_card_get", { card_id: key }) as {
      version: string;
      questions: { node_id: string; answers: { node_id: string }[] }[];
      comments: { node_id: string }[];
      outcomes: { node_id: string }[];
    };
    workWrite("hylla_card_delete", {
      card_key: key,
      version: read.version,
      thread: [
        ...read.comments.map((c) => c.node_id),
        ...read.outcomes.map((o) => o.node_id),
        ...read.questions.flatMap((q) => [
          q.node_id,
          ...q.answers.map((a) => a.node_id),
        ]),
      ],
    });

    // The open card asks what to do; the words stay to copy.
    await wd.until("the card-gone question", () =>
      wd.find('[data-testid="kanban-card-gone-ask"]'),
    );
    await settle('[data-testid="kanban-card-gone-ask"]');
    await shot("draft-gone-asked");
    await clickWords(
      '[data-testid="kanban-card-gone-ask"] button',
      "Keep it open",
    );
    await wd.until("the question closed", async () =>
      (await wd.find('[data-testid="kanban-card-gone-ask"]')) === null
        ? true
        : null,
    );

    await typeInBox(" And one more.");
    const gone = await wd.until("the card's gone notice", () =>
      text('[data-testid="draft-card-gone"]'),
    );
    expect(gone).toBe(
      "This card was deleted, so this draft is no longer kept on the board. Your words are still here: copy them before you leave.",
    );
    expect(
      await wd.run<string | null>(
        `return document.querySelector('[data-testid="draft-card-gone"]')?.getAttribute("role") ?? null;`,
      ),
    ).toBe("status");
    // A deletion is no error: nothing in the box says one.
    expect(await count('[data-testid="draft-refused"]')).toBe(0);
    expect(await count(`${COMMENT_FORM} [role="alert"]`)).toBe(0);
    expect(await commentBox()).toBe(`${MINE} And one more.`);
    expect(await text(`${COMMENT_FORM} [data-testid="composer-held"]`)).toBe(
      "This card was deleted, so nothing can be sent to it.",
    );
    await wd.run(
      `document.querySelector('[data-testid="draft-card-gone"]')?.scrollIntoView({ block: "center" }); return true;`,
    );
    await settle('[data-testid="draft-card-gone"]');
    await shot("draft-gone");
  }, 240_000);

  it("a run's card refuses its draft in plain words, keeps the words, and tries no more", async () => {
    await showBoard();
    const step = `button[data-step-key="${RUN_STEP}"]`;
    // Seeded before launch by the Rust test that runs this spec; without it
    // there is no run card to refuse a draft.
    const runCard = await wd
      .until("the seeded run's card on the board", () =>
        wd.run<string | null>(
          `return document.querySelector(arguments[0])?.getAttribute("data-card-id") ?? null;`,
          step,
        ),
      )
      .catch((e: unknown) => {
        throw new Error(
          `no run card "${RUN_STEP}" on the board: run this spec through real_app_draft_refusal_said_on_the_real_desktop (src-tauri/tests/real_app_board_specs.rs), which seeds it. ${String(e)}`,
        );
      });
    await resetSaves();
    await openComment(step, "the run's card on the board");
    const MINE = `Words for a run's card ${stamp}`;
    await typeInBox(MINE);

    // What the person sees first, as the page renders it: `innerText` leaves
    // out a shut disclosure's content, so the board's own words must not
    // be in it.
    const shown = (css: string) =>
      wd.run<string | null>(
        `const el = document.querySelector(arguments[0]); return el instanceof HTMLElement ? el.innerText : null;`,
        css,
      );
    const refused = await wd.until("the refusal said", () =>
      shown('[data-testid="draft-refused"]'),
    );
    expect(refused).toContain(
      "The board keeps no draft for a run's step, so it did not save this draft.",
    );
    expect(refused).toContain(
      "Your words are still here, on this device only.",
    );
    expect(refused).not.toContain("carries no board column");
    expect(refused).not.toContain("hylla.work@");
    // The board's own words wait, shut, behind the alert's one control.
    expect(
      await wd.run<boolean>(
        `const d = document.querySelector('[data-testid="draft-refused"] details');
         return d instanceof HTMLDetailsElement && !d.open && (d.textContent ?? "").includes("carries no board column");`,
      ),
    ).toBe(true);
    expect(
      await wd.run<boolean>(
        `const s = document.querySelector('[data-testid="draft-refused"] details > summary');
         if (!(s instanceof HTMLElement)) return false;
         s.click();
         return s.parentElement instanceof HTMLDetailsElement && s.parentElement.open;`,
      ),
    ).toBe(true);
    expect(await shown('[data-testid="draft-refused"]')).toContain(
      "carries no board column",
    );
    await settle('[data-testid="draft-refused"]');
    await shot("draft-refused-run-card-detail");
    // Shut again, so the picture below is what the person sees first.
    await wd.run(
      `document.querySelector('[data-testid="draft-refused"] details > summary')?.click(); return true;`,
    );
    expect(
      await wd.run<boolean>(
        `return document.querySelector('[data-testid="draft-refused"] details')?.open === false;`,
      ),
    ).toBe(true);
    expect(
      await wd.run<string | null>(
        `return document.querySelector('[data-testid="draft-refused"]')?.getAttribute("role") ?? null;`,
      ),
    ).toBe("alert");
    expect(await commentBox()).toBe(MINE);
    // Each key is a change, offered once more after a refusal; a refusal of
    // an early save can show while the last key's save still waits out its
    // debounce. Counted once the saves the typing caused have all gone, so
    // only a retry can move the count after.
    let settled = await saves(runCard);
    const first = await wd.until("the typing's saves all sent", async () => {
      await new Promise((r) => setTimeout(r, SAVE_AFTER_WITH_ROOM_MS));
      const now = await saves(runCard);
      const still = now === settled;
      settled = now;
      return still ? now : null;
    });
    // The counter saw the refused save, so a count that stays put below is
    // the page sending nothing, not the counter seeing nothing.
    expect(first).toBeGreaterThanOrEqual(1);

    // Past a save and a retry's wait: a refusal is said once and not tried
    // again. Watched as it happens, since the "not reached" line is hidden
    // while a refusal shows and a later read alone could miss it coming.
    await wd.run(
      `window.__draftRefusedUnsaved = false;
       const look = () => {
         if (document.querySelector('[data-testid="draft-unsaved"]') !== null ||
             (document.body.textContent ?? "").includes("once the board can be reached"))
           window.__draftRefusedUnsaved = true;
       };
       window.__draftRefusedWatch?.disconnect();
       window.__draftRefusedWatch = new MutationObserver(look);
       window.__draftRefusedWatch.observe(document.body, { subtree: true, childList: true, characterData: true });
       look();
       return true;`,
    );
    await new Promise((r) => setTimeout(r, PAST_A_RETRY_MS));
    const unsavedSeen = await wd.run<boolean>(
      `window.__draftRefusedWatch?.disconnect(); return window.__draftRefusedUnsaved === true;`,
    );
    expect(await saves(runCard)).toBe(first);
    expect(unsavedSeen).toBe(false);
    expect(await count('[data-testid="draft-refused"]')).toBe(1);
    expect(await commentBox()).toBe(MINE);

    await wd.run(
      `document.querySelector('[data-testid="draft-refused"]')?.scrollIntoView({ block: "center" }); return true;`,
    );
    await settle('[data-testid="draft-refused"]');
    await shot("draft-refused-run-card");
  }, 240_000);

  it("an ordinary card keeps its draft with no notice at all", async () => {
    const key = `realapp-draftref-control-${stamp}`;
    const card = mint(key, `A card that keeps its draft ${stamp}`);
    await openComment(
      `[data-board-card-id="${card}"]`,
      "the card on the board",
    );
    const MINE = `Words the board keeps ${stamp}`;
    await typeInBox(MINE);
    await wd.until("the draft on the board", async () =>
      (await commentDraft(card))?.text === MINE ? true : null,
    );
    // Past the save that landed: a notice drawn late would show by now.
    await new Promise((r) => setTimeout(r, SAVE_AFTER_WITH_ROOM_MS));
    expect(await count('[data-testid="draft-refused"]')).toBe(0);
    expect(await count('[data-testid="draft-unsaved"]')).toBe(0);
    expect(await count('[data-testid="draft-card-gone"]')).toBe(0);
    expect(await count(`${COMMENT_FORM} [role="alert"]`)).toBe(0);
    expect(await commentBox()).toBe(MINE);
    await settle(COMMENT_FORM);
    await shot("draft-control");
  }, 240_000);
});
