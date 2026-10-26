import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { cliEnv, serveFolder, workWrite } from "../e2e/work-writes";
import { WebDriver } from "./webdriver";

/**
 * A DRAFT WITH NO RECIPIENT, ON THE REAL DESKTOP APP (DL-738 item 4, DL-720).
 * The person saves a new card with no one picked; it lands in Drafts, where
 * no agent sees it. They go on writing it, which only its maker may. Leaving
 * Drafts while it names no one is refused, naming why; once someone is
 * picked it is sent to them alone. Every step is read back from the screen,
 * and screenshots are written to be read.
 *
 * The phone and the iPad reach the same desktop commands over the link;
 * `cmd_hylla.rs` (`a_draft_for_no_one_is_saved_continued_and_sent_from_the_phone`)
 * proves that path.
 *
 * Opt-in, as every test that opens a window is (`board.test.ts` says how):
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
const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

function settingsSet(key: string, value: unknown): void {
  const set = spawnSync(
    CLI as string,
    ["settings", "set", key, JSON.stringify(value)],
    { env: cliEnv(), cwd: serveFolder(), encoding: "utf8", timeout: 60_000 },
  );
  if (set.status !== 0)
    throw new Error(`settings set ${key}: ${set.stderr ?? ""}`);
}

describe.skipIf(!declared)("drafts on the real desktop app", () => {
  let wd: WebDriver;
  let reports = "";
  let n = 0;
  const stamp = Date.now().toString(36);
  const TITLE = `An idea for later ${stamp}`;
  const RENAMED = `A sharper idea ${stamp}`;
  let id = "";

  async function shot(name: string): Promise<void> {
    if (!SHOTS) return;
    mkdirSync(SHOTS, { recursive: true });
    writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
  }

  async function axe(selector: string): Promise<unknown[]> {
    const require = createRequire(import.meta.url);
    const source = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");
    await wd.run(`${source}; return true;`);
    return wd.runAsync<unknown[]>(
      `const done = arguments[arguments.length - 1];
       window.axe.run(document.querySelector(arguments[0]), { runOnly: { type: "tag", values: arguments[1] } })
         .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
         .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
      selector,
      WCAG,
    );
  }

  /**
   * A click by AppKit's own mouse on the first element `css` matches whose
   * words are `words`, when given: a menu opens on the press itself, which a
   * WebDriver click never sends.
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

  /**
   * Each part of `css` drawn outside `within`'s right or left edge, or the
   * window's, by its words: a row that spills is cut off where it ends.
   */
  const spilled = (css: string, within: string) =>
    wd.run<string[]>(
      `const box = document.querySelector(arguments[1]).getBoundingClientRect();
       const right = Math.min(box.right, document.documentElement.clientWidth);
       return [...document.querySelectorAll(arguments[0])].flatMap((e) => {
         const r = e.getBoundingClientRect();
         return r.left >= box.left - 0.5 && r.right <= right + 0.5 ? [] : [(e.textContent ?? "").trim() + " " + Math.round(r.left) + "-" + Math.round(r.right) + " in " + Math.round(box.left) + "-" + Math.round(right)];
       });`,
      css,
      within,
    );

  /**
   * Whether what `css` matches is drawn whole: its own opacity and every
   * ancestor's at 1, so a picture of it shows it, never a frame of its
   * entrance with the page through it.
   */
  const opaque = (css: string) =>
    wd.run<string>(
      `let e = document.querySelector(arguments[0]);
       if (e === null) return "missing";
       for (; e !== null; e = e.parentElement) {
         const o = getComputedStyle(e).opacity;
         if (o !== "1") return (e.getAttribute("role") ?? e.tagName) + " at opacity " + o;
       }
       return "whole";`,
      css,
    );

  /**
   * Ends every entrance on the page once `css` is drawn, its backdrop's
   * included: a window parked behind others stops animating, so a fade-in
   * stays part way for good and a picture shows the page through it. The
   * state each ends at is the one a person sees. A spinner, which never
   * ends, is left running.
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

  /** Types `value` into the field labelled `label` inside `scope`. */
  async function typeInto(
    scope: string,
    label: string,
    value: string,
  ): Promise<void> {
    const attr = `data-realapp-${label.toLowerCase()}`;
    const field = await wd.until(`the ${label} field`, async () =>
      (await wd.run<boolean>(
        `document.querySelector("[${attr}]")?.removeAttribute("${attr}");
         const l = [...document.querySelectorAll(arguments[0] + " label")].find((l) => l.textContent === arguments[1]);
         const f = l ? document.getElementById(l.htmlFor) : null;
         f?.setAttribute("${attr}", "");
         return f !== null;`,
        scope,
        label,
      ))
        ? wd.find(`[${attr}]`)
        : null,
    );
    await wd.clear(field);
    await wd.type(field, value);
  }

  async function showBoard(): Promise<void> {
    const back = await wd.find('[data-testid="kanban-card-back"]');
    if (back) await wd.click(back);
    if (await wd.find("[data-board-page]")) return;
    await wd.click(await wd.hyllaTab("Board"));
    await wd.until("the board in the page", () => wd.find("[data-board-page]"));
  }

  /** Opens the draft and its header, where its own controls are. */
  async function openDraft(): Promise<void> {
    await showBoard();
    await wd.run(
      `document.querySelector('[data-board-card-id="' + arguments[0] + '"]')?.scrollIntoView({ block: "center", inline: "center" }); return true;`,
      id,
    );
    await wd.click(
      await wd.until("the draft on the board", () =>
        wd.find(`[data-board-card-id="${id}"]`),
      ),
    );
    await wd.until("the card open", () =>
      wd.find('[data-testid="kanban-card-detail"]'),
    );
    const toggle = await wd.until("the header toggle", () =>
      wd.find('[data-testid="kanban-card-head-toggle"]'),
    );
    if (
      (await wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-card-head-toggle"]')?.getAttribute("aria-expanded") ?? null;`,
      )) !== "true"
    )
      await wd.click(toggle);
  }

  beforeAll(async () => {
    process.env.HYLLA_WORK_DB = path.join(DATA as string, "work.db");
    process.env.HYLLA_E2E_HYLLA_BIN = CLI;
    reports = path.join(path.dirname(DATA as string), "drafts-native");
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
  }, 120_000);

  afterAll(async () => {
    await wd?.close();
  });

  it("saves a new card for no one into Drafts, where no agent sees it", async () => {
    await showBoard();
    await wd.click(
      await wd.until("New card", () =>
        wd.find('[data-testid="kanban-new-card-open"]'),
      ),
    );
    await typeInto('[data-testid="kanban-new-card"]', "Title", TITLE);
    await typeInto(
      '[data-testid="kanban-new-card"]',
      "Details",
      "First words, for no one yet.",
    );
    // No one picked: every chip taken off.
    for (;;) {
      const chip = await wd.find(
        '[data-testid="kanban-new-card-form"] [data-composer-to] button[aria-label^="Remove "]',
      );
      if (chip === null) break;
      await wd.click(chip);
    }
    await wd.until("Create held, Save draft ready", async () =>
      (await wd.run<boolean>(
        `const f = document.querySelector('[data-testid="kanban-new-card-form"]');
         const save = [...f.querySelectorAll("button")].find((b) => b.textContent.trim() === "Save draft");
         const create = f.querySelector('button[type="submit"]');
         return save !== undefined && !save.hasAttribute("aria-disabled") && create.getAttribute("aria-disabled") === "true";`,
      ))
        ? true
        : null,
    );
    await shot("drafts-1-new-card-no-one");
    await wd.run(
      `[...document.querySelectorAll('[data-testid="kanban-new-card-form"] button')].find((b) => b.textContent.trim() === "Save draft")?.scrollIntoView({ block: "center" }); return true;`,
    );
    // Save draft and Create card both inside the narrow pane, neither cut.
    expect(
      await spilled(
        '[data-testid="kanban-new-card-form"] [data-composer-send-row] button',
        '[data-testid="kanban-new-card-form"]',
      ),
    ).toEqual([]);
    await shot("drafts-1b-save-draft");
    expect(await axe('[data-testid="kanban-new-card"]')).toEqual([]);
    await clickWords(
      '[data-testid="kanban-new-card-form"] button',
      "Save draft",
    );
    id = await wd.until("the draft in Drafts", () =>
      wd.run<string | null>(
        `const c = [...document.querySelectorAll('section[data-column="drafts"] [data-board-card-id]')]
           .find((e) => (e.textContent ?? "").includes(arguments[0]));
         return c?.getAttribute("data-board-card-id") ?? null;`,
        TITLE,
      ),
    );
    await wd.run(
      `document.querySelector('[data-board-card-id="' + arguments[0] + '"]')?.scrollIntoView({ block: "center", inline: "center" }); return true;`,
      id,
    );
    await shot("drafts-2-saved-in-drafts");
    // No agent reads it.
    const key = id.split("/card/")[1] as string;
    expect(() => workWrite("hylla_card_get", { card_id: key })).toThrow(
      /does not exist in work\.db/,
    );
  }, 180_000);

  it("goes on being written by its maker", async () => {
    await openDraft();
    await clickWords(
      '[data-testid="kanban-card-detail"] button',
      "Edit title and text",
    );
    const dialog = '[role="dialog"]';
    await wd.until("the edit open", () => wd.find(dialog));
    await typeInto(dialog, "Title", RENAMED);
    await typeInto(dialog, "Text", "Written further on the desktop.");
    await settle(dialog);
    expect(await opaque(dialog)).toBe("whole");
    await shot("drafts-3-editing");
    expect(await axe(dialog)).toEqual([]);
    await clickWords(`${dialog} button`, "Save");
    await wd.until("saved", async () =>
      (await text('[data-testid="kanban-answer-status"]')) ===
      "Saved the title and text."
        ? true
        : null,
    );
    await wd.until("the new title", async () =>
      ((await text('[data-testid="kanban-card-detail"] h2')) ?? "").includes(
        RENAMED,
      )
        ? true
        : null,
    );
    await shot("drafts-4-saved-text");
  }, 180_000);

  it("is refused leaving Drafts while it names no one, and sent to whom it names once picked", async () => {
    await openDraft();
    await clickWords(
      '[data-testid="kanban-card-detail"] button[aria-label="Card actions"]',
    );
    const offered = await wd.until("the send item", () =>
      wd.run<string | null>(
        `return [...document.querySelectorAll('[role="menuitem"]')].map((i) => i.textContent.trim()).find((t) => t.startsWith("Send to ")) ?? null;`,
      ),
    );
    expect(offered).toMatch(/: no one picked yet$/);
    await settle('[role="menu"]');
    expect(await opaque('[role="menu"]')).toBe("whole");
    await shot("drafts-5-menu-no-one");
    await clickWords('[role="menuitem"]', offered);
    const refused = await wd.until("the refusal", () =>
      text('[data-testid="kanban-card-actions-error"]'),
    );
    expect(refused).toContain("goes to no one yet, so it stays in Drafts");
    // The list closes on the choice, so the refusal is not hidden under it.
    await wd.until("the card's list closed", async () =>
      (await wd.find('[role="menu"]')) === null ? true : null,
    );
    await shot("drafts-6-refused");
    expect(
      await wd.run<string | null>(
        `return document.querySelector('[data-board-card-id="' + arguments[0] + '"]')?.closest("section[data-column]")?.getAttribute("data-column") ?? null;`,
        id,
      ),
    ).toBe("drafts");

    // Pick who gets it, then send.
    await clickWords(
      '[data-testid="kanban-card-detail"] button',
      "Change who gets this card",
    );
    await clickWords('[role="dialog"] label', ORCH);
    await clickWords('[role="dialog"] button', "Save");
    await wd.until("now goes to", async () =>
      (await text('[data-testid="kanban-answer-status"]')) ===
      `Now goes to ${ORCH}.`
        ? true
        : null,
    );
    // The refusal named a reason the pick just put right, so it is gone.
    await wd.until("the old refusal gone", async () =>
      (await wd.find('[data-testid="kanban-card-actions-error"]')) === null
        ? true
        : null,
    );
    await shot("drafts-6b-refusal-cleared");
    await clickWords(
      '[data-testid="kanban-card-detail"] button[aria-label="Card actions"]',
    );
    const send = await wd.until("the send item", () =>
      wd.run<string | null>(
        `return [...document.querySelectorAll('[role="menuitem"]')].map((i) => i.textContent.trim()).find((t) => t.startsWith("Send to ")) ?? null;`,
      ),
    );
    expect(send).toMatch(new RegExp(`: goes to ${ORCH}$`));
    await settle('[role="menu"]');
    expect(await opaque('[role="menu"]')).toBe("whole");
    await shot("drafts-7-menu-goes-to");
    await clickWords('[role="menuitem"]', send);
    const sent = await wd.until("sent", async () => {
      const said = await text('[data-testid="kanban-answer-status"]');
      return said?.startsWith("Sent to ") ? said : null;
    });
    expect(sent).toMatch(new RegExp(`^Sent to ${ORCH}\\. It is in .+ now\\.$`));
    await shot("drafts-8-sent");
    expect(await axe('[data-testid="kanban-card-detail"]')).toEqual([]);

    // Out of Drafts the agent reads it, and the send line went to it alone.
    const key = id.split("/card/")[1] as string;
    const read = workWrite("hylla_card_get", { card_id: key }) as {
      title: string;
      comments: { change?: { action: string }; to?: string[] }[];
    };
    expect(read.title).toBe(RENAMED);
    const moved = read.comments.filter((c) => c.change?.action === "moved");
    expect(moved.at(-1)?.to).toEqual([ORCH]);
  }, 180_000);

  /** The draft of a comment on `card`, as the desktop keeps it, or null. */
  async function commentDraft(
    card: string,
  ): Promise<{ text: string; to: string[]; version: string } | null> {
    const got = await wd.invoke("hylla_draft_get", {
      request: { card_id: card },
    });
    if ("err" in got) throw new Error(`hylla_draft_get: ${String(got.err)}`);
    return got.ok as { text: string; to: string[]; version: string } | null;
  }

  /** Opens `card` and its comment box. */
  async function openComment(card: string): Promise<void> {
    await showBoard();
    await wd.run(
      `document.querySelector('[data-board-card-id="' + arguments[0] + '"]')?.scrollIntoView({ block: "center", inline: "center" }); return true;`,
      card,
    );
    await wd.click(
      await wd.until("the card on the board", () =>
        wd.find(`[data-board-card-id="${card}"]`),
      ),
    );
    const fold =
      '[data-testid="kanban-card-detail"] [data-testid="kanban-comment-form"] [data-testid="composer-fold"]';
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
    await wd.until("the comment box open", () =>
      wd.find('[data-testid="kanban-comment-form"] textarea'),
    );
  }

  /** What the comment box holds. */
  const commentBox = () =>
    wd.run<string | null>(
      `return document.querySelector('[data-testid="kanban-comment-form"] textarea')?.value ?? null;`,
    );

  it("keeps a comment for no one on the board, opens it as the other device left it, and sends it (DL-738)", async () => {
    const key = `realapp-drafts-comment-${stamp}`;
    const made = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `A card to comment on ${stamp}`,
      body: "Minted by drafts.test.ts.",
    }) as { node_id: string };
    const card = made.node_id;
    await openComment(card);
    // No one picked: the author the reply starts with is taken off, from
    // the list a narrow pane folds the row into as from its chips. Radix
    // opens the list on the pointer's press, which the driver's click does
    // not send: pressed in the page, as a mouse presses it.
    await wd.until("the To list", () =>
      wd.run<boolean | null>(
        `const b = document.querySelector('[data-testid="kanban-comment-form"] [data-testid="composer-to-add"], [data-testid="kanban-comment-form"] [data-testid="composer-to-folded"]');
         b?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerType: "mouse" }));
         return b ? true : null;`,
      ),
    );
    for (;;) {
      const ticked = await wd.find(
        '[role="menu"] [role="menuitemcheckbox"][aria-checked="true"]',
      );
      if (ticked === null) break;
      await wd.click(ticked);
    }
    await wd.run(
      `document.querySelector('[role="menu"]')?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); return true;`,
    );
    await wd.until("no one picked", async () =>
      (await wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-comment-form"] [data-composer-to]')?.getAttribute("data-recipients") ?? null;`,
      )) === "[]"
        ? true
        : null,
    );
    const box = await wd.until("the comment box", () =>
      wd.find('[data-testid="kanban-comment-form"] textarea'),
    );
    const MINE = `Half a thought, for no one yet ${stamp}`;
    await wd.type(box, MINE);
    // Send waits for someone to be picked.
    expect(
      await wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-comment-form"] button[type="submit"]')?.getAttribute("aria-disabled") ?? null;`,
      ),
    ).toBe("true");
    const kept = await wd.until("the draft on the board", async () => {
      const d = await commentDraft(card);
      return d?.text === MINE ? d : null;
    });
    expect(kept.to).toEqual([]);
    await shot("drafts-9-comment-for-no-one");
    // No agent reads it.
    const agentRead = workWrite("hylla_card_get", { card_id: key });
    expect(JSON.stringify(agentRead)).not.toContain(MINE);

    // The phone writes on and picks the orchestrator, through the same
    // desktop command its link calls (`cmd_hylla.rs` proves it alike).
    const PHONE = `Half a thought, finished on the phone ${stamp}`;
    const fromPhone = await wd.invoke("hylla_draft_save", {
      request: {
        card_id: card,
        text: PHONE,
        to: [ORCH],
        base: kept.version,
      },
    });
    expect(fromPhone).toMatchObject({ ok: { outcome: "saved" } });
    await showBoard();
    await openComment(card);
    await wd.until("the phone's text in the box", async () =>
      (await commentBox()) === PHONE ? true : null,
    );
    await wd.until("the phone's pick", async () =>
      (await wd.run<string | null>(
        `return document.querySelector('[data-testid="kanban-comment-form"] [data-composer-to]')?.getAttribute("data-recipients") ?? null;`,
      )) === JSON.stringify([ORCH])
        ? true
        : null,
    );
    await shot("drafts-10-opened-from-the-phone");

    // Both write at once: the phone saves first, then the desktop's save
    // over the version it read is refused, and both texts are shown.
    const now = (await commentDraft(card)) as { version: string };
    const RIVAL = `The phone wrote this meanwhile ${stamp}`;
    await wd.invoke("hylla_draft_save", {
      request: { card_id: card, text: RIVAL, to: [ORCH], base: now.version },
    });
    await wd.type(
      await wd.until("the comment box", () =>
        wd.find('[data-testid="kanban-comment-form"] textarea'),
      ),
      " And more from the Mac.",
    );
    const clash = await wd.until("the clash said", () =>
      text('[data-testid="draft-clash"]'),
    );
    expect(clash).toContain("This draft changed on the other device");
    expect(clash).toContain(RIVAL);
    expect(await commentBox()).toBe(`${PHONE} And more from the Mac.`);
    await settle('[data-testid="draft-clash"]');
    // Both texts read whole (Rule Zero): nothing from the notice up to the
    // comment box, or inside it, cuts its words off into a scroll.
    expect(
      await wd.run<string[]>(
        `const clash = document.querySelector('[data-testid="draft-clash"]');
         const form = clash.closest('[data-testid="kanban-comment-form"]');
         const cut = [];
         const look = (e) => {
           const s = getComputedStyle(e);
           if (s.overflowY !== "visible" && e.scrollHeight > e.clientHeight + 1)
             cut.push((e.getAttribute("data-testid") ?? e.tagName) + " " + e.scrollHeight + ">" + e.clientHeight);
         };
         for (let e = clash; e !== null && e !== form; e = e.parentElement) look(e);
         clash.querySelectorAll("*").forEach(look);
         return cut;`,
      ),
    ).toEqual([]);
    await shot("drafts-11-both-texts-kept");
    expect(await axe('[data-testid="kanban-card-detail"]')).toEqual([]);
    await clickWords('[data-testid="draft-clash"] button', "Keep my text");
    await wd.until("the Mac's text on the board", async () =>
      (await commentDraft(card))?.text === `${PHONE} And more from the Mac.`
        ? true
        : null,
    );

    // Sent: the comment is in the thread, and the draft is gone everywhere.
    await clickWords(
      '[data-testid="kanban-comment-form"] button[type="submit"]',
    );
    await wd.until("the comment in the thread", () =>
      wd.run<boolean | null>(
        `return [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
           .some((x) => (x.textContent ?? "").includes(arguments[0])) || null;`,
        "And more from the Mac.",
      ),
    );
    await wd.until("the draft gone", async () =>
      (await commentDraft(card)) === null ? true : null,
    );
    await shot("drafts-12-comment-sent");
    const sent = workWrite("hylla_card_get", { card_id: key }) as {
      comments: { body: string; to?: string[] }[];
    };
    expect(sent.comments.at(-1)?.body).toBe(`${PHONE} And more from the Mac.`);
    expect(sent.comments.at(-1)?.to).toEqual([ORCH]);
  }, 240_000);
});
