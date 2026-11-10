import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  cliEnv,
  serveFolder,
  type WorkCall,
  workWrite,
  workWrites,
} from "../e2e/work-writes";
import { Channel } from "./channel";
import { type PagePoint, WebDriver } from "./webdriver";

/**
 * "@" PICKS WHO A TEXT GOES TO, `[[` LINKS ONE KIND AT A TIME, AND A CARD'S
 * OWN RECIPIENTS CHANGE AFTER IT IS MADE, on the real desktop app (DL-681,
 * DL-687, DL-688). The keys are typed through AppKit, one trusted key each,
 * as a keyboard types them; the session told is the product's own
 * `hylla serve --board-channel`, run here as a child on the app's data dir.
 *
 * Opt-in, as every test that opens a window is (`board-send.test.ts`):
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_DATA_DIR   the app's HYLLA_DATA_DIR
 *   HYLLA_REALAPP_CLI        the `hylla` binary built from the same tree
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 *   HYLLA_REALAPP_HOME       the app's workspace, for the File mode case
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
const CLI = process.env.HYLLA_REALAPP_CLI;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
/** The app's workspace, where a project it may open lies. */
const HOME = process.env.HYLLA_REALAPP_HOME;
const declared =
  WEBDRIVER !== undefined && DATA !== undefined && CLI !== undefined;

const ORCH = "realapp-orchestrator";
const PEER = "realapp-peer";
/** A session that asks on a card and is never told: only a name here. */
const WRITER = "realapp-writer";
const POLL_MS = 200;
const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
const DETAIL = '[data-testid="kanban-card-detail"]';
const FORM = '[data-testid="kanban-comment-form"]';
const ANSWER_FORM = '[data-testid="kanban-answer-form"]';
const BOX = `${FORM} textarea`;
const MENTIONS = `${FORM} [role="listbox"][aria-label="Who to mention"]`;
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-atpicker-native-${process.pid}.json`,
);

/** AppKit's virtual key for each character these cases type. */
const KEY_CODES: Record<string, number> = {
  a: 0,
  s: 1,
  d: 2,
  f: 3,
  h: 4,
  g: 5,
  z: 6,
  x: 7,
  c: 8,
  v: 9,
  b: 11,
  q: 12,
  w: 13,
  e: 14,
  r: 15,
  y: 16,
  t: 17,
  "1": 18,
  "2": 19,
  "@": 19,
  o: 31,
  u: 32,
  "[": 33,
  i: 34,
  p: 35,
  l: 37,
  j: 38,
  k: 40,
  n: 45,
  m: 46,
  ".": 47,
  ",": 43,
  "-": 27,
  " ": 49,
};
const KVK_RETURN = 36;
const KVK_DELETE = 51;
const KVK_ESCAPE = 53;
const KVK_UP = 126;

function settingsSet(key: string, value: unknown): void {
  const set = spawnSync(
    CLI as string,
    ["settings", "set", key, JSON.stringify(value)],
    { env: cliEnv(), cwd: serveFolder(), encoding: "utf8", timeout: 60_000 },
  );
  if (set.status !== 0)
    throw new Error(`settings set ${key}: ${set.stderr ?? ""}`);
}

describe.skipIf(!declared)(
  "@ picks a recipient and [[ links one kind at a time, on the real desktop app",
  () => {
    let wd: WebDriver;
    let peer: Channel;
    const stamp = Date.now().toString(36);

    async function shot(name: string): Promise<void> {
      if (!SHOTS) return;
      mkdirSync(SHOTS, { recursive: true });
      writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
    }

    /**
     * Ends the entrance of `selector`, its ancestors and the open dialog
     * backdrop, then waits until the chain is opaque. A window parked behind
     * others stops animating, so a fade left to end on its own never does,
     * and a shot taken mid-fade shows a see-through surface the person never
     * rests on. Finishing jumps to the state a person sees. A spinner, which
     * never ends, is left running and does not block.
     */
    async function settled(selector: string, what: string): Promise<void> {
      await wd.until(
        `${what} settled and opaque`,
        () =>
          wd.run<true | null>(
            `const el = document.querySelector(arguments[0]);
             if (!el) return null;
             const end = (as) => {
               for (const a of as)
                 if (a.effect?.getComputedTiming().iterations !== Infinity) a.finish();
             };
             end(el.getAnimations({ subtree: true }));
             for (let n = el.parentElement; n; n = n.parentElement) end(n.getAnimations());
             const overlay = document.querySelector('[data-slot="dialog-overlay"][data-state="open"]');
             if (overlay) end(overlay.getAnimations({ subtree: true }));
             for (let n = el; n; n = n.parentElement)
               if (getComputedStyle(n).opacity !== "1") return null;
             return true;`,
            selector,
          ),
        10_000,
      );
    }

    /** axe's WCAG 2.2 AA rules on `selector`; `null` tags runs axe's own set. */
    async function axe(
      selector: string,
      tags: readonly string[] | null = WCAG,
    ): Promise<unknown[]> {
      const require = createRequire(import.meta.url);
      const source = readFileSync(
        require.resolve("axe-core/axe.min.js"),
        "utf8",
      );
      await wd.run(`${source}; return true;`);
      return wd.runAsync<unknown[]>(
        `const done = arguments[arguments.length - 1];
         const only = arguments[1] === null ? {} : { runOnly: { type: "tag", values: arguments[1] } };
         window.axe.run(document.querySelector(arguments[0]), only)
           .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
           .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
        selector,
        tags,
      );
    }

    /** One trusted key through AppKit, as a person presses it. */
    async function key(chars: string, code: number): Promise<void> {
      await wd.nativeInput(NATIVE_REPORT, {
        kind: "key",
        chars,
        key_code: code,
        window: "main",
      });
    }

    /** `text` typed key by key through AppKit; `after` runs after each key. */
    async function typeKeys(
      text: string,
      after?: (typed: string) => Promise<void>,
    ): Promise<void> {
      let typed = "";
      for (const ch of text) {
        const code = KEY_CODES[ch];
        if (code === undefined) throw new Error(`no key code for ${ch}`);
        await key(ch, code);
        typed += ch;
        if (after) await after(typed);
      }
    }

    const boxValue = () =>
      wd.run<string | null>(
        `return document.querySelector(arguments[0])?.value ?? null;`,
        BOX,
      );

    /** The picked mentions the box shows, as their words. */
    const mentionsShown = () =>
      wd.run<string[]>(
        `return [...document.querySelectorAll(arguments[0] + " [data-mention-shown]")].map((m) => m.textContent);`,
        FORM,
      );

    /** The names the "@" list offers now, or null while it is shut. */
    const offered = () =>
      wd.run<string[] | null>(
        `const l = document.querySelector(arguments[0]);
         return l ? [...l.querySelectorAll('[role="option"]')].map((o) => o.textContent) : null;`,
        MENTIONS,
      );

    async function showBoard(): Promise<void> {
      const shownCard = () =>
        wd.run<string | null>(
          `return document.querySelector(arguments[0])?.dataset.cardId ?? null;`,
          DETAIL,
        );
      for (let id = await shownCard(); id !== null; id = await shownCard()) {
        await wd.click(
          await wd.until("Back", () =>
            wd.find('[data-testid="kanban-card-back"]'),
          ),
        );
        const was = id;
        await wd.until("that card gone back from", async () =>
          (await shownCard()) !== was ? true : null,
        );
      }
      if (await wd.find("[data-board-page]")) return;
      const tab = await wd.hyllaTab("Board");
      if (!(await wd.find("[data-board-page]"))) await wd.click(tab);
      await wd.until("the board in the page", () =>
        wd.find("[data-board-page]"),
      );
    }

    /** Opens `id` with its comment box unfolded and focused, as a person does. */
    async function openCard(id: string): Promise<void> {
      await showBoard();
      const opener = await wd.until(
        "the card on the board",
        () => wd.find(`[data-board-card-id="${id}"]`),
        30_000,
      );
      await wd.run(
        `document.querySelector('[data-board-card-id="${id}"]')?.scrollIntoView({ block: "center" });`,
      );
      await wd.click(opener);
      await wd.until("the card open", () => wd.find(DETAIL));
      const fold = await wd.until("the box's fold", () =>
        wd.find(`${DETAIL} [data-testid="composer-fold"]`),
      );
      if (
        (await wd.run<string | null>(
          `return document.querySelector(arguments[0] + ' [data-testid="composer-fold"]')?.getAttribute("aria-expanded") ?? null;`,
          DETAIL,
        )) === "false"
      )
        await wd.click(fold);
      await wd.click(await wd.until("the box", () => wd.find(BOX)));
      await wd.until("the box focused", async () =>
        (await wd.run<boolean>(
          "return document.activeElement === document.querySelector(arguments[0]);",
          BOX,
        ))
          ? true
          : null,
      );
    }

    async function send(): Promise<void> {
      const hold = () =>
        wd.run(
          `const f = document.querySelector(arguments[0]);
           const b = f?.querySelector('button[type="submit"]');
           return {
             disabled: b?.disabled ?? null,
             ariaDisabled: b?.getAttribute('aria-disabled') ?? null,
             describedBy: b?.getAttribute('aria-describedby') ?? null,
             notices: [...(f?.querySelectorAll('[role="alert"], [role="status"], [data-composer-alerts]') ?? [])].map(e => e.textContent),
             threadNotices: [...document.querySelectorAll('[data-testid="kanban-thread-loading"], [data-testid="kanban-thread-stale"]')].map(e => e.textContent),
           };`,
          FORM,
        );
      console.log(`comment Send before wait: ${JSON.stringify(await hold())}`);
      try {
        await wd.click(
          await wd.until("Send sendable", () =>
            wd.find(
              `${FORM} button[type="submit"]:not([aria-disabled="true"]):not(:disabled)`,
            ),
          ),
        );
      } catch (error) {
        try {
          console.log(`comment Send failed: ${JSON.stringify(await hold())}`);
        } catch (diagnosticError) {
          throw new AggregateError(
            [error, diagnosticError],
            "Send failed and its hold state could not be read",
          );
        }
        throw error;
      }
    }

    /** The thread entry holding `words`, marked, or null until it shows. */
    const entry = (words: string) =>
      wd.run<{
        text: string;
        marked: { name: string | null; key: string | null; text: string }[];
      } | null>(
        `const e = [...document.querySelectorAll(arguments[0] + ' [data-entry-id]')]
           .find((x) => (x.textContent ?? "").includes(arguments[1]));
         if (!e) return null;
         return {
           text: e.textContent,
           marked: [...e.querySelectorAll("[data-at-name]")].map((m) => ({
             name: m.getAttribute("data-at-name"),
             key: m.getAttribute("data-ref-key"),
             text: m.textContent,
           })),
         };`,
        DETAIL,
        words,
      );

    /**
     * How the first line of the entry holding `words` lies: whether its fold
     * arrow shares a line with the writer's name, whether it sits on a line
     * with nothing else (name or control), whether it leads every control,
     * and how tall the line is against one line's height. Null until it shows.
     */
    const headOf = (words: string) =>
      wd.run<{
        withName: boolean;
        alone: boolean;
        leads: boolean;
        height: number;
        line: number;
      } | null>(
        `const e = [...document.querySelectorAll(arguments[0] + ' [data-entry-id]')]
           .find((x) => (x.textContent ?? "").includes(arguments[1]));
         const head = e?.querySelector("[data-entry-head]");
         const by = head?.querySelector("[data-entry-by]");
         const arrow = head?.querySelector("[data-fold-arrow]")?.parentElement;
         if (!head || !by || !arrow) return null;
         const a = arrow.getBoundingClientRect();
         const b = by.getBoundingClientRect();
         const across = (r) => r.width > 0 && a.top < r.bottom && r.top < a.bottom;
         const controls = [...head.querySelectorAll("[data-fold-controls] > *")]
           .map((c) => c.getBoundingClientRect())
           .filter((r) => r.width > 0);
         return {
           withName: across(b),
           alone: !across(b) && !controls.some(across),
           leads: controls.every((r) => r.top >= a.bottom - 0.5 || r.left >= a.right - 0.5),
           height: head.getBoundingClientRect().height,
           line: Number.parseFloat(getComputedStyle(head).minHeight),
         };`,
        DETAIL,
        words,
      );

    /**
     * `headOf(words)` in the app's first window, 800 by 600, where the card
     * pane is narrowest: the size is set back after.
     */
    async function headAt800(words: string) {
      const was = await wd.size();
      await wd.setSize(800, 600);
      try {
        await wd.until("the 800x600 window", async () =>
          (await wd.run<number>("return innerWidth;")) <= 800 ? true : null,
        );
        // The entry's first line in the middle of the thread, so the shot
        // shows the whole of it.
        await wd.run(
          `[...document.querySelectorAll(arguments[0] + ' [data-entry-id]')]
             .find((x) => (x.textContent ?? "").includes(arguments[1]))
             ?.querySelector("[data-entry-head]")
             ?.scrollIntoView({ block: "center" });`,
          DETAIL,
          words,
        );
        const head = await wd.until("the entry's first line", () =>
          headOf(words),
        );
        console.log(`800x600 head of "${words}": ${JSON.stringify(head)}`);
        await shot(`head-800x600-${words.replace(/[^a-z]+/gi, "-")}`);
        return head;
      } finally {
        await wd.setSize(was.width, was.height);
      }
    }

    /** The card as the desktop reads it now, over the app's own IPC. */
    async function cardRead(id: string): Promise<{
      title: string;
      body: string;
      to?: string[];
      comments: {
        body: string;
        author: string;
        to?: string[];
        change?: { action: string } | null;
        links?: { key: string; target: Record<string, unknown> }[];
      }[];
    }> {
      const read = await wd.invoke("hylla_kanban_card", { cardId: id });
      if (!("ok" in read)) throw new Error(`card read: ${read.err}`);
      return (read.ok as { free_card: never }).free_card;
    }

    const mintKey = (what: string) => `realapp-at-${what}-${stamp}`;

    /** The call that makes {@link mint}'s card, for a session sending more. */
    const mintCall = (what: string, to: string[]): WorkCall => [
      "hylla_card_create",
      {
        card_id: mintKey(what),
        author: ORCH,
        column: "backlog",
        // `what` leads: the card's header cuts the title to a few letters,
        // and two fresh cards that differ only past the cut draw the same
        // pixels, so their shots could not be told apart.
        title: `${what[0]?.toUpperCase()}${what.slice(1)} at picker ${stamp}`,
        body: "Minted by atpicker.test.ts.",
        to,
      },
    ];

    /**
     * A card to the developer and `to`; `after` goes in the same serve
     * session, for writes the app is first asked about once all are in.
     */
    function mint(
      what: string,
      to: string[],
      after: readonly WorkCall[] = [],
    ): { key: string; id: string } {
      const [made] = workWrites([mintCall(what, to), ...after]) as [
        { node_id: string },
      ];
      return { key: mintKey(what), id: made.node_id };
    }

    beforeAll(async () => {
      process.env.HYLLA_WORK_DB = path.join(DATA as string, "work.db");
      process.env.HYLLA_E2E_HYLLA_BIN = CLI;
      settingsSet("board.recipients", { default: [ORCH] });
      settingsSet("board.channel", { poll_interval_ms: POLL_MS });
      peer = await Channel.start(PEER, CLI as string, cliEnv(), serveFolder());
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
      try {
        await peer?.stop();
      } finally {
        await wd?.close();
      }
    });

    it("a new card's picked person joins To and receives the created card", async () => {
      await showBoard();
      await wd.click(
        await wd.until("New card", () =>
          wd.find('[data-testid="kanban-new-card-open"]'),
        ),
      );
      const form = '[data-testid="kanban-new-card-form"]';
      const title = `Mention recipient ${stamp}`;
      await wd.type(
        await wd.until("the title", () => wd.find(`${form} input`)),
        title,
      );
      await wd.click(
        await wd.until("Details", () => wd.find(`${form} textarea`)),
      );
      await typeKeys("ask @realapp-p");
      const option = `${form} [data-mention-name="${PEER}"]`;
      await wd.until("the recipient option", () => wd.find(option));
      await wd.nativeClick(
        NATIVE_REPORT,
        await wd.until("the recipient to pick", () => wd.find(option)),
      );
      const to = await wd.run<string[]>(
        `return JSON.parse(document.querySelector(arguments[0] + " [data-recipients]").getAttribute("data-recipients"));`,
        form,
      );
      expect(to).toEqual([ORCH, PEER]);
      await shot("at-new-card-picked-to");
      const scrollBox = await wd.run<{
        x: number;
        y: number;
        distance: number;
      }>(
        `const body = document.querySelector('[data-new-card-body]');
         const r = body.getBoundingClientRect();
         return {x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2),
           distance: body.scrollHeight};`,
      );
      await wd.wheel(scrollBox.x, scrollBox.y, scrollBox.distance);
      await wd.until("Create card fully reachable by scrolling", async () =>
        (await wd.run<boolean>(
          `const body = document.querySelector('[data-new-card-body]');
           const button = body.querySelector('button[type="submit"]');
           const b = body.getBoundingClientRect(), r = button.getBoundingClientRect();
           return r.height > 0 && r.top >= b.top && r.bottom <= b.bottom
             && r.left >= b.left && r.right <= b.right;`,
        ))
          ? true
          : null,
      );
      await shot("at-new-card-scrolled-action");
      await wd.click(
        await wd.until("Details for keyboard navigation", () =>
          wd.find(`${form} textarea`),
        ),
      );
      const tabStops = await wd.run<number>(
        `return document.querySelectorAll('button, input, textarea, select, a[href], [tabindex]').length;`,
      );
      const focusTrace: unknown[] = [];
      let createFocused = false;
      for (let step = 0; step < tabStops && !createFocused; step++) {
        await key("\t", 48);
        createFocused = await wd.run<boolean>(
          `return document.activeElement === document.querySelector(arguments[0] + ' button[type="submit"]');`,
          form,
        );
        focusTrace.push(
          await wd.run(
            `const el = document.activeElement;
           return {tag: el?.tagName, label: el?.getAttribute('aria-label'),
             text: el?.textContent, tabIndex: el?.tabIndex,
             documentFocused: document.hasFocus()};`,
          ),
        );
      }
      console.log("new card keyboard focus trace", focusTrace);
      await shot("at-new-card-after-tabs");
      expect(createFocused).toBe(true);
      const focusedAction = await wd.run<{
        focusVisible: boolean;
        contained: boolean;
      }>(
        `const button = document.activeElement;
         const body = button.closest('[data-new-card-body]');
         const r = button.getBoundingClientRect(), b = body.getBoundingClientRect();
         return {focusVisible: button.matches(':focus-visible'),
           contained: r.top >= b.top && r.bottom <= b.bottom
             && r.left >= b.left && r.right <= b.right};`,
      );
      console.log("new card focused action", focusedAction);
      expect(focusedAction.contained).toBe(true);
      console.log(
        "NOT OBSERVED: Create card's drawn focus ring in the parked native page; focused-page composer coverage is required",
        { focusVisible: focusedAction.focusVisible },
      );
      // Create card pressed by its own key, as a keyboard person presses it,
      // and the shot taken once the form has gone: the state Return leads
      // to, never the focused button again, which `at-new-card-after-tabs`
      // already shows. No ring draws there: WebKit matches no `:focus` in
      // the parked, inactive window (`links.test.ts` says the same).
      await key("\r", KVK_RETURN);
      await wd.until("the new card form gone after Return", async () =>
        (await wd.find(form)) === null ? true : null,
      );
      await shot("at-new-card-keyboard-action");
      const delivered = await wd.until(
        "the recipient receives the new card",
        async () => {
          peer.assertRunning();
          return (
            peer.events.find((event) => event.content.includes(title)) ?? null
          );
        },
      );
      expect(delivered.meta.card_id).toBeTruthy();
      const read = await cardRead(
        `hylla.work@main/card/${delivered.meta.card_id}`,
      );
      expect(read).not.toBeNull();
      expect(read.title).toBe(title);
      expect(read.to).toEqual([ORCH, PEER]);
      expect(read.body).toBe(`ask [@${PEER}](./ref/r1) `);
      // The delivery line lives on the card, under "Made by": the card is
      // opened and the line naming the peer, past pending, scrolled into
      // view, so the shot shows what the person reads about delivery.
      const madeId = `hylla.work@main/card/${delivered.meta.card_id}`;
      await openCard(madeId);
      const peerLine = `${DETAIL} [data-card-made-by] ~ [data-testid="delivery"] [data-delivery-state]:not([data-delivery-state="pending"])`;
      await wd.until("the card's delivery line naming the peer", () =>
        wd.run<true | null>(
          `const l = [...document.querySelectorAll(arguments[0])]
             .find((x) => JSON.parse(x.getAttribute("data-delivery-names") ?? "[]").includes(arguments[1]));
           if (!l) return null;
           l.scrollIntoView({ block: "center" });
           return true;`,
          peerLine,
          PEER,
        ),
      );
      await shot("at-new-card-delivered");
    }, 240_000);

    it("typing @ offers who may be picked with focus kept in the box; a pick is a mention and a recipient, and the session is told once", async () => {
      const card = mint("pick", ["developer"]);
      await openCard(card.id);
      await typeKeys("ask @");
      const all = await wd.until("the @ list", offered);
      expect(all).toContain(PEER);
      expect(all).toContain(ORCH);
      expect(
        await wd.run<{ focus: boolean; chosen: string | null }>(
          `const b = document.querySelector(arguments[0]);
           return {
             focus: document.activeElement === b,
             chosen: document.getElementById(b.getAttribute("aria-activedescendant") ?? "")?.textContent ?? null,
           };`,
          BOX,
        ),
      ).toEqual({ focus: true, chosen: all?.[0] ?? null });
      await shot("at-1-list");
      expect(await axe(FORM)).toEqual([]);

      await typeKeys("realapp-p");
      expect(
        await wd.until("the list narrowed", async () => {
          const o = await offered();
          return o !== null && o.length === 1 ? o : null;
        }),
      ).toEqual([PEER]);
      await shot("at-2-narrowed");
      await key("\r", KVK_RETURN);
      // The box shows the name, highlighted, never the link it stands for.
      await wd.until("the mention in the box", async () =>
        (await boxValue()) === `ask @${PEER} ` ? true : null,
      );
      expect(
        await wd.run<string[]>(
          `return [...document.querySelectorAll(arguments[0] + " [data-mention-shown]")].map((m) => m.textContent);`,
          FORM,
        ),
      ).toEqual([`@${PEER}`]);
      expect(await offered()).toBeNull();
      expect(
        await wd.run<string[]>(
          `return JSON.parse(document.querySelector(arguments[0] + " [data-recipients]")?.getAttribute("data-recipients") ?? "[]");`,
          FORM,
        ),
      ).toContain(PEER);
      await shot("at-3-picked");

      await typeKeys("please look.");
      await send();
      const sent = await wd.until(
        "the comment with its mention",
        () => entry("please look."),
        30_000,
      );
      expect(sent.marked).toEqual([
        { name: PEER, key: "r1", text: `@${PEER}` },
      ]);
      // The sent comment with its delivery line to the peer in view, taken
      // before the 800x600 head shot: the window already runs at 800x600, so
      // a shot after it repeated the head shot byte for byte.
      await wd.until("the comment's delivery line naming the peer", () =>
        wd.run<true | null>(
          `const e = [...document.querySelectorAll(arguments[0] + ' [data-entry-id]')]
             .find((x) => (x.textContent ?? "").includes(arguments[1]));
           const l = [...(e?.querySelectorAll('[data-delivery-state]:not([data-delivery-state="pending"])') ?? [])]
             .find((x) => JSON.parse(x.getAttribute("data-delivery-names") ?? "[]").includes(arguments[2]));
           if (!l) return null;
           l.scrollIntoView({ block: "end" });
           return true;`,
          DETAIL,
          "please look.",
          PEER,
        ),
      );
      await shot("at-4-sent-mention");
      // A mention draws the Rendered and Raw switch on the line: the fold
      // arrow leads the controls, so it never sits alone on a line of its own.
      const head = await headAt800("please look.");
      expect(head?.alone, JSON.stringify(head)).toBe(false);
      expect(head?.leads, JSON.stringify(head)).toBe(true);
      expect(await axe(DETAIL)).toEqual([]);

      const read = await cardRead(card.id);
      const comment = read.comments.find((c) => c.body.includes("please"));
      expect(comment?.body).toBe(`ask [@${PEER}](./ref/r1) please look.`);
      expect(comment?.to).toContain(PEER);
      expect(comment?.links).toEqual([
        {
          key: "r1",
          target: expect.objectContaining({ kind: "person", name: PEER }),
        },
      ]);
      // The session hears the comment, once.
      await wd.until("the session told", async () =>
        peer.about(card.key).length > 0 ? true : null,
      );
      // An absence, which no event shows: a second telling would come on a
      // later check of the channel, so the channel is given several.
      await new Promise((r) => setTimeout(r, 4 * POLL_MS));
      expect(peer.about(card.key)).toHaveLength(1);
    }, 240_000);

    it("an email address and an @ that matches no one type and send untouched, the list never taking a key", async () => {
      const card = mint("email", ["developer"]);
      await openCard(card.id);
      const TEXT = "mail evan@example.com, @zz x.";
      const openAfter: string[] = [];
      await typeKeys(TEXT, async (typed) => {
        if ((await offered()) !== null) openAfter.push(typed);
      });
      // Open only right after a word-starting @, shut by the next key.
      expect(openAfter).toEqual(["mail evan@example.com, @"]);
      expect(await boxValue()).toBe(TEXT);
      await shot("at-5-email-typed");
      await send();
      const sent = await wd.until("the comment", () => entry("evan@example"));
      expect(sent.text).toContain(TEXT);
      expect(sent.marked).toEqual([]);
      // Plain words, the reader's own: no Respond and no Rendered and Raw
      // switch. The head also carries the written time, so in this narrow
      // pane the controls may take the line under the writer, as the head's
      // rule allows; the arrow still leads them and never stands alone.
      const head = await headAt800("evan@example");
      expect(head?.alone, JSON.stringify(head)).toBe(false);
      expect(head?.leads, JSON.stringify(head)).toBe(true);
      const read = await cardRead(card.id);
      const comment = read.comments.find((c) => c.body === TEXT);
      expect(comment?.links ?? []).toEqual([]);
      expect(comment?.to).not.toContain(PEER);

      // @ then Delete: the list goes with the @.
      await wd.click(await wd.until("the box", () => wd.find(BOX)));
      await typeKeys("hi @");
      await wd.until("the list", offered);
      await key("\u007f", KVK_DELETE);
      await wd.until("the list gone with the @", async () =>
        (await offered()) === null ? true : null,
      );
      expect(await boxValue()).toBe("hi ");
    }, 240_000);

    it("[[ shows one kind at a time from a tab row; a comment is picked inside its card, and the link names both", async () => {
      // One serve session: the picker is first opened once all three are in.
      const [rule, , made] = workWrites([
        [
          "hylla_card_create",
          {
            card_id: `realapp-at-rule-${stamp}`,
            author: ORCH,
            column: "backlog",
            title: `Attachments ride ${stamp}`,
            body: "The rule every file follows.",
          },
        ],
        [
          "hylla_card_comment",
          {
            card_key: `realapp-at-rule-${stamp}`,
            author: ORCH,
            body: "A linked file is a pointer.",
          },
        ],
        mintCall("modes", ["developer"]),
      ]) as [{ node_id: string }, unknown, { node_id: string }];
      const card = { key: mintKey("modes"), id: made.node_id };
      await openCard(card.id);
      await typeKeys("see [[");
      const tabs = await wd.until("the tab row", () =>
        wd.run<{ name: string; selected: string | null }[] | null>(
          `const t = document.querySelector('[data-link-picker] [role="tablist"]');
           return t ? [...t.querySelectorAll('[role="tab"]')].map((x) => ({ name: x.textContent, selected: x.getAttribute("aria-selected") })) : null;`,
        ),
      );
      expect(tabs).toEqual([
        { name: "File", selected: "false" },
        { name: "Card", selected: "true" },
        { name: "Comment", selected: "false" },
      ]);
      await shot("modes-1-card");
      // axe's own rules, as `links.test.ts` runs them on the open picker: in
      // a short pinned area the picker scrolls the box under the held "To"
      // line by design, and WCAG 2.2's target-size then reads the box as a
      // covered target (a finding on the card, not passed over here).
      expect(await axe(FORM, null)).toEqual([]);

      await wd.click(
        await wd.until("the Comment tab", () =>
          wd.find('[data-link-picker] [data-link-mode-tab="comment"]'),
        ),
      );
      expect(
        await wd.until("the Comment tab chosen", () =>
          wd.run<string[] | null>(
            `const p = document.querySelector('[data-link-picker]');
             if (p?.getAttribute("data-link-mode") !== "comment") return null;
             return [...p.querySelectorAll('[role="tab"][aria-selected="true"]')].map((t) => t.textContent);`,
          ),
        ),
      ).toEqual(["Comment"]);
      await wd.until("This card, offered first", () =>
        wd.run<boolean | null>(
          `const o = document.querySelector('[data-link-picker] [role="option"]');
           return (o && o.textContent.includes("This card")) || null;`,
        ),
      );
      // The tabs fade their colour across, and a parked window never ends
      // that fade, so the shot showed Card still lit after Comment was
      // chosen. Ending it, then reading the colour, proves what the shot
      // shows: cards listed inside Comment mode, under the Comment tab.
      await settled('[data-link-picker] [role="tablist"]', "the tab row");
      const lit = await wd.run<{ comment: string; card: string } | null>(
        `const bg = (m) => {
           const t = document.querySelector('[data-link-picker] [data-link-mode-tab="' + m + '"]');
           return t ? getComputedStyle(t).backgroundColor : null;
         };
         const comment = bg("comment"), card = bg("card");
         return comment !== null && card !== null ? { comment, card } : null;`,
      );
      expect(lit, "the tabs drawn").not.toBeNull();
      // The tab not chosen rests clear; only the chosen one is filled.
      expect(lit?.card, `Card unlit: ${JSON.stringify(lit)}`).toBe(
        "rgba(0, 0, 0, 0)",
      );
      expect(lit?.comment, `Comment lit: ${JSON.stringify(lit)}`).not.toBe(
        "rgba(0, 0, 0, 0)",
      );
      await shot("modes-2-comment-cards");
      const query = '[data-link-picker] [role="combobox"]';
      /** Return on the row named `words`, once the query has chosen it. */
      const returnOn = async (words: string) => {
        try {
          await wd.until(`${words}, chosen`, () =>
            wd.run<boolean | null>(
              `const q = document.querySelector(arguments[0]);
               const o = q && document.getElementById(q.getAttribute("aria-activedescendant") ?? "");
               return (o && o.textContent.includes(arguments[1])) || null;`,
              query,
              words,
            ),
          );
        } catch (error) {
          // What the combobox names against the row cmdk marks chosen: a
          // stale id with a chosen row present is a naming fault, no chosen
          // row is a list fault, and a busy list is a page still landing.
          let state: string;
          try {
            state = JSON.stringify(
              await wd.run(
                `const q = document.querySelector(arguments[0]);
                 const active = q?.getAttribute("aria-activedescendant") ?? null;
                 const named = active === null ? null : document.getElementById(active);
                 const list = document.getElementById(q?.getAttribute("aria-controls") ?? "");
                 const cmdkList = document.querySelector('[data-link-picker] [cmdk-list]');
                 return {
                   query: q?.value ?? null,
                   activeDescendant: active,
                   activeFound: named !== null,
                   activeInList: named !== null && list?.contains(named) === true,
                   activeText: named?.textContent ?? null,
                   selected: [...document.querySelectorAll('[data-link-picker] [cmdk-item][aria-selected="true"]')]
                     .map((r) => ({ id: r.id, text: r.textContent })),
                   rows: [...document.querySelectorAll('[data-link-picker] [cmdk-item]')]
                     .map((r) => ({ id: r.id, text: r.textContent })),
                   listId: list?.id ?? null,
                   listBusy: list?.getAttribute("aria-busy") ?? null,
                   cmdkListBusy: cmdkList?.getAttribute("aria-busy") ?? null,
                 };`,
                query,
              ),
            );
          } catch (diagnosticError) {
            throw new AggregateError(
              [error, diagnosticError],
              `${words}, chosen: failed and the picker state could not be read`,
            );
          }
          if (SHOTS) {
            // A failed write must not hide the timeout it was saving.
            try {
              mkdirSync(SHOTS, { recursive: true });
              writeFileSync(
                path.join(
                  SHOTS,
                  `modes-chosen-${words.replace(/[^a-z0-9]+/gi, "-")}.json`,
                ),
                state,
              );
            } catch (writeError) {
              throw new AggregateError(
                [error, writeError],
                `${words}, chosen: failed, picker state ${state}, not saved`,
              );
            }
          }
          throw new Error(`${String(error)}; picker state: ${state}`, {
            cause: error,
          });
        }
        await key("\r", KVK_RETURN);
      };
      await wd.type(
        await wd.until("the query", () => wd.find(query)),
        `attachments ride ${stamp}`,
      );
      await returnOn(`Attachments ride ${stamp}`);
      await wd.until("the card's comments", () =>
        wd.run<boolean | null>(
          `const p = document.querySelector('[data-link-picker]');
           return (p && p.textContent.includes("Comments on Attachments ride") && [...p.querySelectorAll('[role="option"]')].some((o) => o.textContent.includes("A linked file is a pointer."))) || null;`,
        ),
      );
      await shot("modes-3-comments-in-card");
      await returnOn("A linked file is a pointer.");
      // The box shows the link as its words, underlined, never its Markdown.
      const words = `Comment by ${ORCH} on Attachments ride ${stamp}`;
      const linked = await wd.until("the comment link in the box", async () => {
        const v = await boxValue();
        return v?.includes(words) ? v : null;
      });
      expect(linked).toBe(`see ${words}`);
      expect(
        await wd.run<string[]>(
          `return [...document.querySelectorAll(arguments[0] + " [data-link-shown]")].map((m) => m.textContent);`,
          FORM,
        ),
      ).toEqual([words]);
      await shot("modes-4-link-shown-as-words");
      expect(await axe(FORM, null)).toEqual([]);
      // Edited inside, by one Delete at its end, it is plain words.
      await key("\u007f", KVK_DELETE);
      await wd.until("the link gone to plain words", async () =>
        (await wd.run<number>(
          `return document.querySelectorAll(arguments[0] + " [data-link-shown]").length;`,
          FORM,
        )) === 0
          ? true
          : null,
      );
      const edited = `see ${words.slice(0, -1)}`;
      expect(await boxValue()).toBe(edited);
      await send();
      await wd.until("the comment sent", () => entry("see Comment by"));
      const read = await cardRead(card.id);
      const comment = read.comments.find((c) => c.body.startsWith("see "));
      // The link went with the edit: the words are sent as typed.
      expect(comment?.body).toBe(edited);
      expect(comment?.links ?? []).toEqual([]);

      // Picked again and sent untouched: the text keeps the link.
      await wd.click(await wd.until("the box", () => wd.find(BOX)));
      await typeKeys("and [[");
      await wd.until("the picker", () => wd.find(query));
      await wd.click(
        await wd.until("the Comment tab", () =>
          wd.find('[data-link-picker] [data-link-mode-tab="comment"]'),
        ),
      );
      await wd.type(
        await wd.until("the query", () => wd.find(query)),
        `attachments ride ${stamp}`,
      );
      await returnOn(`Attachments ride ${stamp}`);
      await returnOn("A linked file is a pointer.");
      await wd.until("the link in the box", async () =>
        (await boxValue()) === `and ${words}` ? true : null,
      );
      await send();
      await wd.until("the linked comment sent", () => entry("and Comment by"));
      const again = (await cardRead(card.id)).comments.find((c) =>
        c.body.startsWith("and "),
      );
      expect(again?.body).toBe(`and [${words}](./ref/r1)`);
      expect(again?.links?.[0]?.target).toEqual(
        expect.objectContaining({ kind: "comment", card_id: rule.node_id }),
      );
      await shot("modes-4-sent");
    }, 240_000);

    it("a card's own recipients change after it is made: a line names who, the added session is told once, the removed one hears nothing more", async () => {
      const card = mint("to", ["developer"]);
      await openCard(card.id);
      /** The card's "Change who gets this card", found anew each time. */
      const change = () =>
        wd.until("Change who gets this card", () =>
          wd
            .run<boolean>(
              `const b = [...document.querySelectorAll(arguments[0] + " button")].find((x) => x.textContent.trim() === "Change who gets this card");
               b?.setAttribute("data-realapp-change", "");
               return b !== undefined;`,
              DETAIL,
            )
            .then((f) => (f ? wd.find("[data-realapp-change]") : null)),
        );
      await wd.click(await change());
      const tick = async (name: string) =>
        wd.click(
          await wd.until(`the ${name} box`, () =>
            wd
              .run<boolean>(
                `const l = [...document.querySelectorAll("fieldset label")].find((x) => x.textContent.trim() === arguments[0]);
                 const i = l?.querySelector("input");
                 i?.setAttribute("data-realapp-tick", arguments[0]);
                 return i != null;`,
                name,
              )
              .then((f) =>
                f ? wd.find(`[data-realapp-tick="${name}"]`) : null,
              ),
          ),
        );
      const save = async () =>
        wd.click(
          await wd.until("Save", () =>
            wd
              .run<boolean>(
                `const b = [...document.querySelectorAll("fieldset button")].find((x) => x.textContent.trim() === "Save");
                 b?.setAttribute("data-realapp-save", "");
                 return b !== undefined;`,
              )
              .then((f) => (f ? wd.find("[data-realapp-save]") : null)),
          ),
        );
      await tick(PEER);
      // The dialog fades and zooms in; the shot waits for it to rest open.
      await settled(
        '[data-slot="dialog-content"][data-state="open"]:has(fieldset)',
        "the Who gets this card dialog",
      );
      await settled(
        '[data-slot="dialog-overlay"][data-state="open"]',
        "the dialog's backdrop",
      );
      await shot("to-1-editing");
      expect(await axe(DETAIL)).toEqual([]);
      await save();
      /** The line `words`, or a throw with what the desktop refused. */
      const line = (words: string) =>
        wd.until(`the line "${words}"`, async () => {
          const refused = await wd.run<string | null>(
            `return document.querySelector(arguments[0] + ' fieldset [role="alert"]')?.textContent ?? null;`,
            DETAIL,
          );
          if (refused !== null) throw new Error(`refused: ${refused}`);
          return entry(words);
        });
      await line(`Added ${PEER}.`);
      expect((await cardRead(card.id)).to).toEqual(["developer", PEER]);
      await shot("to-2-added");
      // Told once, by the card, naming who added it.
      await wd.until("the added session told", async () =>
        peer.about(card.key).length > 0 ? true : null,
      );
      // An absence, which no event shows: a second telling would come on a
      // later check of the channel, so the channel is given several.
      await new Promise((r) => setTimeout(r, 4 * POLL_MS));
      const told = peer.about(card.key);
      expect(told).toHaveLength(1);
      expect(told[0]?.meta.kind).toBe("card");
      expect(told[0]?.content).toMatch(
        new RegExp(`^developer added you to card ${card.key}:`),
      );

      await wd.click(await change());
      await tick(PEER);
      await save();
      await line(`Removed ${PEER}.`);
      // Written to everyone the card now goes to, read back from the card:
      // had the removal done nothing, this comment would reach the peer.
      const after = (await cardRead(card.id)).to;
      expect(after).toEqual(["developer"]);
      // Shot while the card says who it now goes to: the later comment's
      // banner takes that line's place, and a shot after it proves nothing
      // about the removal.
      await wd.until("the removal's status line", async () =>
        (await wd.run<string | null>(
          `return document.querySelector(arguments[0] + ' [data-testid="kanban-answer-status"]')?.textContent ?? null;`,
          DETAIL,
        )) === "Now goes to developer."
          ? true
          : null,
      );
      await shot("to-3-removed");
      workWrite("hylla_card_comment", {
        card_key: card.key,
        author: ORCH,
        body: "After the removal.",
        to: after,
      });
      await wd.until("the later comment", () => entry("After the removal."));
      // An absence, which no event shows: a telling of the later comment
      // would come on a later check of the channel, so it is given several.
      await new Promise((r) => setTimeout(r, 4 * POLL_MS));
      expect(peer.about(card.key)).toHaveLength(1);

      // DL-694: a default taken off this card is not pre-ticked on its next
      // item; another card still starts with it.
      const toRow = () =>
        wd.run<string[] | null>(
          `const r = document.querySelector(arguments[0] + " [data-recipients]");
           return r ? JSON.parse(r.getAttribute("data-recipients") ?? "[]") : null;`,
          FORM,
        );
      const theirs = `realapp-at-theirs-${stamp}`;
      const made = workWrite("hylla_card_create", {
        card_id: theirs,
        author: PEER,
        column: "backlog",
        title: `At picker theirs ${stamp}`,
        body: "Made by the peer, sent to the default.",
        to: ["developer", ORCH],
      }) as { node_id: string };
      await openCard(made.node_id);
      expect(await wd.until("the To row", toRow)).toEqual([ORCH]);
      await wd.click(await change());
      await tick(ORCH);
      await save();
      await line(`Removed ${ORCH}.`);
      expect((await cardRead(made.node_id)).to).toEqual(["developer"]);
      await wd.click(await wd.until("the box", () => wd.find(BOX)));
      // A reply starts with the card's own recipients; naming no one but the
      // person now, it starts with the card's author, never the default
      // taken off (card q-card-text-editors-2026-10-26, question 2: A).
      expect(
        await wd.until("the To row without the removed default", async () => {
          const r = await toRow();
          return r !== null && !r.includes(ORCH) ? r : null;
        }),
      ).toEqual([PEER]);
      await shot("to-4-removed-default-not-ticked");
      const other = mint("other", ["developer"]);
      await openCard(other.id);
      expect(await wd.until("the To row", toRow)).toEqual([ORCH]);
      await shot("to-5-other-card-keeps-default");
    }, 240_000);

    /** The comment box's To row, by name, in order; null while it is not drawn. */
    const toRowNow = () =>
      wd.run<string[] | null>(
        `const r = document.querySelector(arguments[0] + " [data-recipients]");
         return r ? JSON.parse(r.getAttribute("data-recipients") ?? "[]") : null;`,
        FORM,
      );

    /** Presses the button inside `scope` whose accessible name is `name`. */
    async function pressNamed(scope: string, name: string): Promise<void> {
      await wd.click(
        await wd.until(`the button "${name}"`, () =>
          wd
            .run<boolean>(
              `document.querySelectorAll("[data-realapp-press]").forEach((x) => x.removeAttribute("data-realapp-press"));
               const b = [...document.querySelectorAll(arguments[0] + " button, " + arguments[0] + " [role=menuitemcheckbox]")]
                 .find((x) => (x.getAttribute("aria-label") ?? x.textContent ?? "").trim() === arguments[1]);
               b?.setAttribute("data-realapp-press", "");
               return b !== undefined;`,
              scope,
              name,
            )
            .then((f) => (f ? wd.find("[data-realapp-press]") : null)),
        ),
      );
    }

    it("DL-694: a default taken off a card after a send kept the To row's order is not pre-ticked on its next comment", async () => {
      settingsSet("board.recipients", { default: [PEER, ORCH] });
      try {
        const made = workWrite("hylla_card_create", {
          card_id: `realapp-at-kept-${stamp}`,
          author: WRITER,
          column: "backlog",
          title: `At picker kept ${stamp}`,
          body: "Made by a third session, sent to both defaults.",
          to: ["developer", PEER, ORCH],
        }) as { node_id: string };
        const card = { id: made.node_id };
        await openCard(card.id);
        // A reply starts with the card's own recipients, here both defaults.
        expect(
          await wd.until("the To row from the card's recipients", async () => {
            const r = await toRowNow();
            return r?.length === 2 ? r : null;
          }),
        ).toEqual([PEER, ORCH]);
        // The person puts orchestrator first: peer off, then back on, last,
        // in the list of who gets it, whether the row is drawn or folded.
        // Its button opens on a key, as a keyboard person opens it: Radix
        // opens a menu on a pointer's press, never on a bare click event.
        const tickInList = async (name: string) => {
          await wd.until("the list's button focused", () =>
            wd.run<boolean | null>(
              `const b = document.querySelector(arguments[0] + ' [data-testid="composer-to-add"], ' + arguments[0] + ' [data-composer-to] [data-testid="composer-to-line"]');
               b?.focus();
               return (b !== null && document.activeElement === b) || null;`,
              FORM,
            ),
          );
          await key("\r", KVK_RETURN);
          await wd.until("the list open", () => wd.find('[role="menu"]'));
          await pressNamed('[role="menu"]', name);
        };
        await tickInList(PEER);
        await wd.until("peer off", async () => {
          const r = await toRowNow();
          return r?.length === 1 ? r : null;
        });
        await tickInList(PEER);
        expect(
          await wd.until("orchestrator first", async () => {
            const r = await toRowNow();
            return r?.[0] === ORCH && r.length === 2 ? r : null;
          }),
        ).toEqual([ORCH, PEER]);
        await wd.click(await wd.until("the box", () => wd.find(BOX)));
        await typeKeys("in my order.");
        // Where the keys went, before Send: an empty box with focus off it
        // and the To list still open says the click on the box only shut
        // the list, so the text was never typed; never a send that failed.
        const typedInto = await wd.run<{
          box: string | null;
          boxFocused: boolean;
          menuOpen: boolean;
          active: {
            tag: string | null;
            testid: string | null;
            role: string | null;
            label: string | null;
            text: string | null;
          };
        }>(
          `const box = document.querySelector(arguments[0]);
           const a = document.activeElement;
           return {
             box: box?.value ?? null,
             boxFocused: a === box,
             menuOpen: document.querySelector('[role="menu"]') !== null,
             active: {
               tag: a?.tagName ?? null,
               testid: a?.getAttribute("data-testid") ?? null,
               role: a?.getAttribute("role") ?? null,
               label: a?.getAttribute("aria-label") ?? null,
               text: (a?.textContent ?? "").slice(0, 80) || null,
             },
           };`,
          BOX,
        );
        console.log(`comment box before Send: ${JSON.stringify(typedInto)}`);
        expect(
          typedInto.box,
          `"in my order." must be in the comment box before Send: ${JSON.stringify(typedInto)}`,
        ).toBe("in my order.");
        await send();
        const afterSend = await wd.run<{
          draft: string | null;
          busy: string | null;
          card: string | null;
          button: { disabled: boolean | null; ariaDisabled: string | null };
        }>(
          `const box = document.querySelector(arguments[0]);
           const button = document.querySelector(arguments[1] + ' button[type="submit"]');
           return {
             draft: box?.value ?? null,
             busy: box?.getAttribute('aria-busy') ?? null,
             card: document.querySelector(arguments[2])?.dataset.cardId ?? null,
             button: {
               disabled: button?.disabled ?? null,
               ariaDisabled: button?.getAttribute('aria-disabled') ?? null,
             },
           };`,
          BOX,
          FORM,
          DETAIL,
        );
        expect(
          afterSend.draft === "" || afterSend.busy === "true",
          `Send must clear the draft or start sending: ${JSON.stringify(afterSend)}`,
        ).toBe(true);
        await wd.until("the comment sent", () => entry("in my order."));
        expect((await cardRead(card.id)).comments.at(-1)?.to).toEqual([
          ORCH,
          PEER,
        ]);
        await shot("kept-1-sent-in-my-order");
        // "Change who gets this card" takes orchestrator off.
        await pressNamed(DETAIL, "Change who gets this card");
        await wd.click(
          await wd.until(`the ${ORCH} box`, () =>
            wd
              .run<boolean>(
                `const l = [...document.querySelectorAll("fieldset label")].find((x) => x.textContent.trim() === arguments[0]);
                 const i = l?.querySelector("input");
                 i?.setAttribute("data-realapp-tick", arguments[0]);
                 return i != null;`,
                ORCH,
              )
              .then((f) =>
                f ? wd.find(`[data-realapp-tick="${ORCH}"]`) : null,
              ),
          ),
        );
        await pressNamed("fieldset", "Save");
        await wd.until(`the line "Removed ${ORCH}."`, () =>
          entry(`Removed ${ORCH}.`),
        );
        expect((await cardRead(card.id)).to).toEqual(["developer", PEER]);
        await wd.click(await wd.until("the box", () => wd.find(BOX)));
        const row = await wd.until("the To row after the removal", async () => {
          const r = await toRowNow();
          return r !== null && r.length > 0 ? r : null;
        });
        await shot("kept-2-next-comment-to-row");
        expect(row).toEqual([PEER]);
      } finally {
        settingsSet("board.recipients", { default: [ORCH] });
      }
    }, 240_000);

    it("a picked @name edited into plain words takes off the To row whom the pick added", async () => {
      const card = mint("unpick", ["developer"]);
      await openCard(card.id);
      expect(await wd.until("the To row", toRowNow)).toEqual([ORCH]);
      await typeKeys("ask @realapp-p");
      await wd.until("the list narrowed", async () => {
        const o = await offered();
        return o !== null && o.length === 1 ? o : null;
      });
      await key("\r", KVK_RETURN);
      expect(
        await wd.until("the pick on the To row", async () => {
          const r = await toRowNow();
          return r?.includes(PEER) ? r : null;
        }),
      ).toEqual([ORCH, PEER]);
      await shot("unpick-1-picked");
      // The space after it, then the last letter of the name: plain words.
      await key("\u007f", KVK_DELETE);
      await key("\u007f", KVK_DELETE);
      await wd.until("the mention gone to plain words", async () =>
        (await wd.run<number>(
          `return document.querySelectorAll(arguments[0] + " [data-mention-shown]").length;`,
          FORM,
        )) === 0
          ? true
          : null,
      );
      expect(await boxValue()).toBe(`ask @${PEER.slice(0, -1)}`);
      expect(
        await wd.until(
          "the pick off the To row",
          async () => {
            const r = await toRowNow();
            return r !== null && !r.includes(PEER) ? r : null;
          },
          10_000,
        ),
      ).toEqual([ORCH]);
      await shot("unpick-2-edited-off-to-row");
      expect(await axe(FORM)).toEqual([]);
      // What is sent agrees with the row: plain words, no link, no pick.
      await send();
      await wd.until("the plain comment sent", () =>
        entry(`ask @${PEER.slice(0, -1)}`),
      );
      const sent = (await cardRead(card.id)).comments.at(-1);
      expect(sent?.body).toBe(`ask @${PEER.slice(0, -1)}`);
      expect(sent?.to).toEqual([ORCH]);
      expect(sent?.links ?? []).toEqual([]);
    }, 240_000);

    it("Edit > Undo in the comment box takes back the typing, and the app goes on", async () => {
      const card = mint("undo", ["developer"]);
      await openCard(card.id);
      await typeKeys("ask hello");
      await key("\u007f", KVK_DELETE);
      await key("\u007f", KVK_DELETE);
      await wd.until("the Deletes in the box", async () =>
        (await boxValue()) === "ask hel" ? true : null,
      );
      // An empty box after Undo looks like a box never typed in; this shot
      // shows the typing that Undo then takes back.
      await shot("undo-0-typed");
      // The Edit menu's Undo, as choosing it sends it: up the responder
      // chain, where the window, not the webview, answers `undo:`.
      const chosen = await wd.nativeInput(NATIVE_REPORT, {
        kind: "menu_item",
        chars: "z",
      });
      expect(chosen).toEqual(
        expect.objectContaining({ action: "undo:", sent: true }),
      );
      // WebKit keeps one unbroken run of typing, its Deletes too, as one
      // step to undo, as Safari does.
      expect(
        await wd.until("the typing undone", async () => {
          const v = await boxValue();
          return v !== null && v !== "ask hel" ? v : null;
        }),
      ).toBe("");
      await shot("undo-1-typing-undone");
      // Alive, and the box still takes keys.
      await typeKeys("ok");
      await wd.until("the box typed in again", async () =>
        (await boxValue()) === "ok" ? true : null,
      );
    }, 240_000);

    /** One click at a page point, by AppKit's own mouse. */
    const clickAt = (at: PagePoint) => wd.nativeClickAt(NATIVE_REPORT, at);

    const caretAt = () =>
      wd.run<number>(
        "return document.querySelector(arguments[0]).selectionStart;",
        BOX,
      );

    const undoGeometry = () =>
      wd.run(
        `const b = document.querySelector(arguments[0]); const r = b.getBoundingClientRect(); const s = getComputedStyle(b); return { value: b.value, rect: { x: r.x, y: r.y, width: r.width, height: r.height }, scroll: [b.scrollLeft, b.scrollTop, b.scrollWidth, b.scrollHeight], selection: [b.selectionStart, b.selectionEnd, b.selectionDirection], styles: Object.fromEntries(["font-family", "font-size", "font-weight", "font-style", "font-stretch", "font-variant-caps", "line-height", "letter-spacing", "word-spacing", "padding-top", "padding-right", "padding-bottom", "padding-left", "border-top-width", "border-right-width", "border-bottom-width", "border-left-width", "box-sizing", "direction", "width", "text-align", "text-indent", "white-space-collapse", "text-wrap-mode", "overflow-wrap", "tab-size"].map(k => { const value = s.getPropertyValue(k); if (value === "") throw new Error("INVALID undo geometry: empty computed style " + k); return [k, value]; })) };`,
        BOX,
      );

    // turn back on and fix once the feature is built; card atpicker-undo-takes-two-2026-11-03
    it.skip("Edit > Undo that brings back a pick's @name edited off brings back its recipient and its link, and the send carries both", async () => {
      const card = mint("undo-pick", ["developer"]);
      await openCard(card.id);
      expect(await wd.until("the To row", toRowNow)).toEqual([ORCH]);
      // Every edit the box takes, as WebKit names it, and the undo manager as
      // each native input found it: a failing Undo below says what it undid.
      await wd.run(
        `window.__boxEdits = [];
         for (const kind of ["beforeinput", "input"])
           document.addEventListener(kind, (e) => {
             if (!e.target.matches?.(arguments[0])) return;
             window.__boxEdits.push({ kind, type: e.inputType, value: e.target.value, focused: document.activeElement === e.target });
           }, true);
         return true;`,
        BOX,
      );
      const boxEdits = () => wd.run<unknown[]>("return window.__boxEdits;");
      const selection = () =>
        wd.run(
          `const b = document.querySelector(arguments[0]); return { value: b.value, start: b.selectionStart, end: b.selectionEnd, direction: b.selectionDirection, active: document.activeElement === b };`,
          BOX,
        );
      const nativeReceipts: unknown[] = [];
      const undoSeen: Record<string, unknown> = {};
      const native = async (label: string, input: Record<string, unknown>) => {
        const beforeSelection = await selection();
        const r = await wd.nativeInput(NATIVE_REPORT, input);
        const afterSelection = await selection();
        undoSeen[label] = { before: r.undo_before, after: r.undo_after };
        nativeReceipts.push({
          label,
          input,
          result: r,
          beforeSelection,
          afterSelection,
        });
        console.log(
          "undo-pick-native-receipt",
          JSON.stringify(nativeReceipts.at(-1)),
        );
        return r;
      };
      const said = async () => {
        const told = JSON.stringify({
          undoSeen,
          nativeReceipts,
          edits: await boxEdits(),
        });
        if (SHOTS) {
          mkdirSync(SHOTS, { recursive: true });
          writeFileSync(path.join(SHOTS, "undo-pick-edits.json"), told);
        }
        return told;
      };
      // One step of Edit > Undo, or Redo with `redo`, chosen from the menu;
      // the box's value once it moves off `from`.
      const step = async (label: string, from: string, redo = false) => {
        const chosen = await native(label, {
          kind: "menu_item",
          chars: "z",
          shift: redo,
        });
        expect(chosen, await said()).toEqual(
          expect.objectContaining({
            action: redo ? "redo:" : "undo:",
            sent: true,
          }),
        );
        return wd.until(`${label} took effect`, async () => {
          const v = await boxValue();
          return v !== from ? v : null;
        });
      };
      await typeKeys("ask @realapp-p");
      await wd.until("the list narrowed", async () => {
        const o = await offered();
        return o !== null && o.length === 1 ? o : null;
      });
      await native("return (pick)", {
        kind: "key",
        chars: "\r",
        key_code: KVK_RETURN,
        window: "main",
      });
      await wd.until("the pick in the box", async () =>
        (await boxValue()) === `ask @${PEER} ` ? true : null,
      );
      expect(
        await wd.until("the pick on the To row", async () => {
          const r = await toRowNow();
          return r?.includes(PEER) ? r : null;
        }),
      ).toEqual([ORCH, PEER]);
      // WebKit keeps one unbroken run of typing as one step to undo. A click
      // puts the caret by the name's last letter and ends the run, so the
      // Delete is a step alone.
      const at = await wd.run<{ x: number; y: number; dpr: number }>(
        `const r = document.querySelector(arguments[0] + " [data-mention-shown]").getBoundingClientRect();
         return { x: r.right - 1, y: (r.top + r.bottom) / 2, dpr: devicePixelRatio };`,
        FORM,
      );
      try {
        const pickedClick = { at, geometry: await undoGeometry() };
        console.log("undo-pick-click-geometry", JSON.stringify(pickedClick));
      } catch (error) {
        // A control prerequisite must not replace the original Undo verdict.
        console.log("undo-pick-click-geometry-invalid", String(error));
      }
      for (const phase of ["down", "up"] as const)
        await native(`click ${phase}`, {
          kind: "left_mouse",
          phase,
          x: at.x,
          y: at.y,
          device_pixel_ratio: at.dpr,
        });
      expect(await caretAt()).toBe(`ask @${PEER}`.length);
      const edited = `ask @${PEER.slice(0, -1)} `;
      await native("delete", {
        kind: "key",
        chars: "\u007f",
        key_code: KVK_DELETE,
        window: "main",
      });
      await wd.until("the mention edited into plain words", async () =>
        (await boxValue()) === edited && (await mentionsShown()).length === 0
          ? true
          : null,
      );
      expect(
        await wd.until("the pick off the To row", async () => {
          const r = await toRowNow();
          return r !== null && !r.includes(PEER) ? r : null;
        }),
      ).toEqual([ORCH]);
      await shot("undo-pick-1-edited-off");
      // The Delete is one undo step of its own: one Undo takes back exactly
      // it, and Redo puts it back. Merged with the pick, one Undo would take
      // the pick back too, and the case below would read as a relink fault.
      expect(
        await step("check undo", edited),
        `one Undo took back more than the Delete: ${await said()}`,
      ).toBe(`ask @${PEER} `);
      expect(
        await step("check redo", `ask @${PEER} `, true),
        `Redo did not put the Delete back: ${await said()}`,
      ).toBe(edited);
      await wd.until("the pick off the To row again", async () => {
        const r = await toRowNow();
        return r !== null && !r.includes(PEER) ? r : null;
      });
      // The Delete is taken back, and the name is a pick again.
      expect(await step("undo", edited), await said()).toBe(`ask @${PEER} `);
      expect(
        await wd.until(
          "the mention back",
          async () => {
            const m = await mentionsShown();
            return m.length > 0 ? m : null;
          },
          10_000,
        ),
      ).toEqual([`@${PEER}`]);
      expect(
        await wd.until(
          "the pick back on the To row",
          async () => {
            const r = await toRowNow();
            return r?.includes(PEER) ? r : null;
          },
          10_000,
        ),
      ).toEqual([ORCH, PEER]);
      await shot("undo-pick-2-undone");
      expect(await axe(FORM)).toEqual([]);
      // A click past the line's end puts the caret after the space, and the
      // text goes on there.
      await clickAt(
        await wd.run<{ x: number; y: number; dpr: number }>(
          `const r = document.querySelector(arguments[0] + " [data-mention-shown]").getBoundingClientRect();
           return { x: r.right + 60, y: (r.top + r.bottom) / 2, dpr: devicePixelRatio };`,
          FORM,
        ),
      );
      expect(await caretAt()).toBe(`ask @${PEER} `.length);
      await typeKeys("please look.");
      await send();
      const sentEntry = await wd.until(
        "the comment with its mention",
        () => entry("please look."),
        30_000,
      );
      expect(sentEntry.marked).toEqual([
        { name: PEER, key: "r1", text: `@${PEER}` },
      ]);
      await shot("undo-pick-3-sent");
      const sent = (await cardRead(card.id)).comments.at(-1);
      expect(sent?.body).toBe(`ask [@${PEER}](./ref/r1) please look.`);
      expect(sent?.to).toEqual([ORCH, PEER]);
      expect(sent?.links).toEqual([
        {
          key: "r1",
          target: expect.objectContaining({ kind: "person", name: PEER }),
        },
      ]);
    }, 240_000);

    it("Edit > Undo after an ordinary typed name uses the picked case's same measured click", async () => {
      // A fresh pick supplies the comparison without running its skipped Undo assertion.
      const pickedCard = mint("undo-typed-geometry", ["developer"]);
      await openCard(pickedCard.id);
      expect(await wd.until("the To row", toRowNow)).toEqual([ORCH]);
      await typeKeys("ask @realapp-p");
      await wd.until("the list narrowed", async () => {
        const o = await offered();
        return o !== null && o.length === 1 ? o : null;
      });
      await key("\r", KVK_RETURN);
      await wd.until("the pick in the box", async () =>
        (await boxValue()) === `ask @${PEER} ` ? true : null,
      );
      expect(
        await wd.until("the pick on the To row", async () => {
          const r = await toRowNow();
          return r?.includes(PEER) ? r : null;
        }),
      ).toEqual([ORCH, PEER]);
      expect(await mentionsShown()).toEqual([`@${PEER}`]);
      const at = await wd.run<PagePoint>(
        `const r = document.querySelector(arguments[0] + " [data-mention-shown]").getBoundingClientRect();
         return { x: r.right - 1, y: (r.top + r.bottom) / 2, dpr: devicePixelRatio };`,
        FORM,
      );
      const pickedClick = { at, geometry: await undoGeometry() };
      const card = mint("undo-typed-control", ["developer"]);
      await openCard(card.id);
      await typeKeys(`ask @${PEER} `);
      await wd.until("the ordinary name typed", async () =>
        (await boxValue()) === `ask @${PEER} ` ? true : null,
      );
      const geometry = await undoGeometry();
      expect(
        await mentionsShown(),
        "INVALID typed control: the ordinary name became a marked mention",
      ).toEqual([]);
      expect(
        await offered(),
        "INVALID typed control: the mention picker is still open",
      ).toBeNull();
      expect(
        await toRowNow(),
        "INVALID typed control: ordinary typing changed the original To recipients",
      ).toEqual([ORCH]);
      console.log(
        "undo-typed-click-geometry",
        JSON.stringify({ picked: pickedClick, typed: geometry }),
      );
      expect(
        geometry,
        "INVALID typed control: textarea/text layout differs from the picked case",
      ).toEqual(pickedClick.geometry);
      const receipts: unknown[] = [];
      const selection = () =>
        wd.run(
          `const b = document.querySelector(arguments[0]); return { value: b.value, start: b.selectionStart, end: b.selectionEnd, direction: b.selectionDirection, active: document.activeElement === b };`,
          BOX,
        );
      const native = async (label: string, input: Record<string, unknown>) => {
        const beforeSelection = await selection();
        const result = await wd.nativeInput(NATIVE_REPORT, input);
        const afterSelection = await selection();
        const receipt = {
          label,
          input,
          result,
          beforeSelection,
          afterSelection,
        };
        receipts.push(receipt);
        console.log("undo-typed-native-receipt", JSON.stringify(receipt));
        return result;
      };
      await wd.run(
        `window.__typedUndoEdits = []; window.__typedUndoListener = e => { if (e.target.matches?.(arguments[0])) window.__typedUndoEdits.push({ kind: e.type, type: e.inputType, value: e.target.value }); }; for (const k of ["beforeinput", "input"]) document.addEventListener(k, window.__typedUndoListener, true); return true;`,
        BOX,
      );
      try {
        const at = pickedClick.at;
        for (const phase of ["down", "up"] as const)
          await native(`click ${phase}`, {
            kind: "left_mouse",
            phase,
            x: at.x,
            y: at.y,
            device_pixel_ratio: at.dpr,
          });
        expect(
          await caretAt(),
          "INVALID typed control: same click did not reach the same caret",
        ).toBe(`ask @${PEER}`.length);
        await native("delete", {
          kind: "key",
          chars: "\u007f",
          key_code: KVK_DELETE,
          window: "main",
        });
        const edited = `ask @${PEER.slice(0, -1)} `;
        await wd.until("the ordinary name edited", async () =>
          (await boxValue()) === edited ? true : null,
        );
        const result = await native("check undo", {
          kind: "menu_item",
          chars: "z",
          shift: false,
        });
        expect(result).toEqual(
          expect.objectContaining({ action: "undo:", sent: true }),
        );
        const value = await wd.until("the ordinary edit undone", async () => {
          const value = await boxValue();
          return value !== edited ? value : null;
        });
        const edits = await wd.run<unknown[]>(
          "return window.__typedUndoEdits;",
        );
        console.log(
          "undo-typed-result",
          JSON.stringify({ value, receipts, edits }),
        );
        expect(
          value,
          `one Undo took back more than the ordinary Delete: ${JSON.stringify({ receipts, edits })}`,
        ).toBe(`ask @${PEER} `);
      } finally {
        await wd.run(
          `for (const k of ["beforeinput", "input"]) document.removeEventListener(k, window.__typedUndoListener, true); delete window.__typedUndoListener; delete window.__typedUndoEdits; return true;`,
        );
      }
    }, 240_000);

    /** The reply box's To row, by name, in order; null while it is not drawn. */
    const replyRowNow = () =>
      wd.run<string[] | null>(
        `const r = document.querySelector(arguments[0] + " [data-recipients]");
         return r ? JSON.parse(r.getAttribute("data-recipients") ?? "[]") : null;`,
        ANSWER_FORM,
      );

    /** A card by `WRITER` to the developer and both defaults, asking one question. */
    function mintAsked(what: string): { key: string; id: string } {
      const key = mintKey(what);
      // One serve session: the card is first opened once it holds its question.
      const [made] = workWrites([
        [
          "hylla_card_create",
          {
            card_id: key,
            author: WRITER,
            column: "backlog",
            title: `At picker ${what} ${stamp}`,
            body: "Minted by atpicker.test.ts.",
            to: ["developer", ORCH, PEER],
          },
        ],
        [
          "hylla_question_ask",
          {
            card_id: key,
            author: WRITER,
            title: "Ship it?",
            body: "Say yes or no.",
          },
        ],
      ]) as [{ node_id: string }];
      return { key, id: made.node_id };
    }

    /** Opens `id` replying to its open question, the reply box drawn. */
    async function openAsked(id: string): Promise<void> {
      await showBoard();
      // A card just made can be drawn again as the board takes it in, so a
      // press on the one found first may miss: found and pressed afresh.
      await wd.until(
        "the card open",
        async () => {
          const opener = await wd.find(`[data-board-card-id="${id}"]`);
          if (opener === null) return null;
          await wd.run(
            `document.querySelector('[data-board-card-id="${id}"]')?.scrollIntoView({ block: "center" });`,
          );
          try {
            await wd.click(opener);
          } catch (e) {
            if (!String(e).includes("stale element reference")) throw e;
            return null;
          }
          return wd.find(DETAIL);
        },
        30_000,
      );
      // The reply box's own fold: a card read before its question shows a
      // comment box, which the question's arrival replaces (`replyTarget`).
      const fold = `${DETAIL} ${ANSWER_FORM} [data-testid="composer-fold"]`;
      const press = await wd.until("the reply box's fold", () => wd.find(fold));
      if (
        (await wd.run<string | null>(
          `return document.querySelector(arguments[0])?.getAttribute("aria-expanded") ?? null;`,
          fold,
        )) === "false"
      )
        await wd.click(press);
      await wd.until("the reply box", () => wd.find(`${ANSWER_FORM} textarea`));
    }

    it("DL-694 in the reply box: a kept To list loses a default the card takes off after, live and reopened, and the reply goes without it", async () => {
      settingsSet("board.recipients", { default: [ORCH, PEER] });
      try {
        const card = mintAsked("reply-kept");
        await openAsked(card.id);
        expect(
          await wd.until("the reply's To row", async () => {
            const r = await replyRowNow();
            return r !== null && r.length === 3 ? r : null;
          }),
        ).toEqual([WRITER, ORCH, PEER]);
        // A pick of the person's own, kept on the device: orchestrator off,
        // then back on, last. Its button opens on a key, as Radix wants; at
        // a narrow width the row folds into one button, so the drawn one.
        const tickInList = async (name: string) => {
          await wd.until("the list's button focused", () =>
            wd.run<boolean | null>(
              `const b = [...document.querySelectorAll(arguments[0] + ' [data-testid="composer-to-add"], ' + arguments[0] + ' [data-testid="composer-to-line"]')]
                 .find((x) => x.getBoundingClientRect().width > 0) ?? null;
               b?.focus();
               return (b !== null && document.activeElement === b) || null;`,
              ANSWER_FORM,
            ),
          );
          await key("\r", KVK_RETURN);
          await wd.until("the list open", () => wd.find('[role="menu"]'));
          await pressNamed('[role="menu"]', name);
          await key("\u001b", KVK_ESCAPE);
          await wd.until("the list shut", async () =>
            (await wd.find('[role="menu"]')) === null ? true : null,
          );
        };
        await tickInList(ORCH);
        await tickInList(ORCH);
        expect(await replyRowNow()).toEqual([WRITER, PEER, ORCH]);
        // The reply typed now, before the card is reopened, so the kept
        // draft is in every shot and the reopened one shows it came back.
        const replyBox = `${ANSWER_FORM} textarea`;
        const replyValue = () =>
          wd.run<string | null>(
            `return document.querySelector(arguments[0])?.value ?? null;`,
            replyBox,
          );
        await wd.click(
          await wd.until("the reply box", () => wd.find(replyBox)),
        );
        await typeKeys("yes ship");
        await wd.until("the reply typed", async () =>
          (await replyValue()) === "yes ship" ? true : null,
        );
        await shot("reply-kept-1-picked");
        // "Change who gets this card" takes orchestrator off the card.
        await pressNamed(DETAIL, "Change who gets this card");
        await wd.click(
          await wd.until(`the ${ORCH} box`, () =>
            wd
              .run<boolean>(
                `const l = [...document.querySelectorAll("fieldset label")].find((x) => x.textContent.trim() === arguments[0]);
                 const i = l?.querySelector("input");
                 i?.setAttribute("data-realapp-tick", arguments[0]);
                 return i != null;`,
                ORCH,
              )
              .then((f) =>
                f ? wd.find(`[data-realapp-tick="${ORCH}"]`) : null,
              ),
          ),
        );
        await pressNamed("fieldset", "Save");
        await wd.until(`the line "Removed ${ORCH}."`, () =>
          entry(`Removed ${ORCH}.`),
        );
        expect((await cardRead(card.id)).to).toEqual(["developer", PEER]);
        expect(
          await wd.until(
            "the reply's To row without the removed default",
            async () => {
              const r = await replyRowNow();
              return r !== null && !r.includes(ORCH) ? r : null;
            },
            10_000,
          ),
        ).toEqual([WRITER, PEER]);
        await shot("reply-kept-2-after-removal");
        await showBoard();
        await openAsked(card.id);
        expect(
          await wd.until("the reply's To row reopened", async () => {
            const r = await replyRowNow();
            return r !== null && r.length > 0 ? r : null;
          }),
        ).toEqual([WRITER, PEER]);
        expect(
          await wd.until("the kept reply back in the box", async () => {
            const v = await replyValue();
            return v !== null && v !== "" ? v : null;
          }),
        ).toBe("yes ship");
        // Reopening refreshes the thread, and while it does the reply waits
        // with Send off; the shot is of the reply a person can send.
        await wd.until("the card's thread up to date", async () =>
          (await wd.find('[data-testid="kanban-thread-stale"]')) === null
            ? true
            : null,
        );
        await shot("reply-kept-3-reopened");
        expect(await axe(ANSWER_FORM)).toEqual([]);
        await wd.click(
          await wd.until("Send reply", () =>
            wd.find(
              `${ANSWER_FORM} button[type="submit"]:not([aria-disabled="true"])`,
            ),
          ),
        );
        const answer = await wd.until("the reply on the card", async () => {
          const read = await wd.invoke("hylla_kanban_card", {
            cardId: card.id,
          });
          if (!("ok" in read)) throw new Error(`card read: ${read.err}`);
          const q = (
            read.ok as {
              free_card: {
                questions?: { answers?: { body: string; to?: string[] }[] }[];
              };
            }
          ).free_card.questions?.[0];
          return q?.answers?.at(-1) ?? null;
        });
        expect(answer.body).toBe("yes ship");
        expect(answer.to).toEqual([WRITER, PEER]);
      } finally {
        settingsSet("board.recipients", { default: [ORCH] });
      }
    }, 240_000);

    it("a question's first line at 800x600 has its fold arrow leading its controls, never alone on a line", async () => {
      const card = mintAsked("question-head");
      await openAsked(card.id);
      const was = await wd.size();
      await wd.setSize(800, 600);
      try {
        await wd.until("the 800x600 window", async () =>
          (await wd.run<number>("return innerWidth;")) <= 800 ? true : null,
        );
        const head = await wd.until("the question's first line", () =>
          wd.run<{ alone: boolean; leads: boolean; controls: number } | null>(
            `const q = document.querySelector(arguments[0] + ' [data-question-id]');
             const head = q?.querySelector("[data-entry-head]");
             const by = head?.querySelector("[data-entry-by]");
             const arrow = head?.querySelector("[data-fold-arrow]")?.parentElement;
             if (!head || !by || !arrow) return null;
             head.scrollIntoView({ block: "center" });
             const a = arrow.getBoundingClientRect();
             const across = (r) => r.width > 0 && a.top < r.bottom && r.top < a.bottom;
             const controls = [...head.querySelectorAll("[data-fold-controls] > *")]
               .map((c) => c.getBoundingClientRect())
               .filter((r) => r.width > 0);
             return {
               alone: !across(by.getBoundingClientRect()) && !controls.some(across),
               leads: controls.every((r) => r.top >= a.bottom - 0.5 || r.left >= a.right - 0.5),
               controls: controls.length,
             };`,
            DETAIL,
          ),
        );
        await shot("question-head-800x600");
        // At least one control, or "leads" holds of nothing.
        expect(head.controls).toBeGreaterThan(0);
        expect({ alone: head.alone, leads: head.leads }).toEqual({
          alone: false,
          leads: true,
        });
      } finally {
        await wd.setSize(was.width, was.height);
      }
    }, 240_000);

    it("an arrow key brings the chosen name into a long @ list's view", async () => {
      const many = Array.from(
        { length: 14 },
        (_, i) => `realapp-m${String(i).padStart(2, "0")}`,
      );
      const card = mint(
        "long-list",
        ["developer"],
        many.map((author) => [
          "hylla_card_comment",
          {
            card_key: mintKey("long-list"),
            author,
            body: `From ${author}.`,
            to: [ORCH],
          },
        ]),
      );
      await openCard(card.id);
      // Respond all exposes the card writers without opening another picker.
      await wd.until(
        "all fourteen writers in the rendered recipient choices",
        () =>
          wd.run<boolean | null>(
            `const detail = document.querySelector(arguments[0]);
           const ready = [...(detail?.querySelectorAll('button[aria-label^="Respond all: "]') ?? [])]
             .some((b) => {
               const names = b.getAttribute("aria-label").slice("Respond all: ".length).split(", ");
               return arguments[1].every((name) => names.includes(name));
             });
           return ready || null;`,
            DETAIL,
            many,
          ),
      );
      await typeKeys("@realapp-m");
      await wd.until("the long list", async () => {
        const o = await offered();
        return o !== null && o.length === many.length ? o : null;
      });
      // Up from the first chooses the last, past the list's fold.
      await key("", KVK_UP);
      const chosen = await wd.until("the last name chosen", () =>
        wd.run<{ text: string | null; inView: boolean } | null>(
          `const b = document.querySelector(arguments[0]);
           const o = document.getElementById(b?.getAttribute("aria-activedescendant") ?? "");
           if (!o || o.textContent !== arguments[1]) return null;
           const l = o.closest('[role="listbox"]').getBoundingClientRect();
           const r = o.getBoundingClientRect();
           return { text: o.textContent, inView: r.top >= l.top - 1 && r.bottom <= l.bottom + 1 };`,
          BOX,
          many.at(-1),
        ),
      );
      await shot("long-list-last-chosen");
      expect(chosen).toEqual({ text: many.at(-1), inView: true });
    }, 240_000);

    it("[[ File mode offers a file in .hylla/attachments, and a comment linking it is sent and shows on the card", async () => {
      // A project as a person has one: git ignores `.hylla/`, and a file
      // saved for a card earlier lies in the default attachments folder.
      // The app opens only a project inside its workspace.
      if (HOME === undefined)
        throw new Error("HYLLA_REALAPP_HOME is not set: no workspace to open");
      const project = path.join(HOME, `atpicker-project-${stamp}`);
      const name = `realapp-sketch-${stamp}.md`;
      const saved = path.join(project, ".hylla", "attachments");
      mkdirSync(saved, { recursive: true });
      writeFileSync(path.join(project, "README.md"), "# A project\n");
      writeFileSync(path.join(project, ".gitignore"), ".hylla/\n");
      writeFileSync(
        path.join(saved, name),
        Array.from({ length: 6 }, (_, i) => `line ${i + 1}`).join("\n"),
      );
      for (const args of [
        ["init", "-q", "-b", "main"],
        ["add", "-A"],
        [
          "-c",
          "user.name=realapp",
          "-c",
          "user.email=realapp@example.com",
          "commit",
          "-q",
          "-m",
          "first",
        ],
      ]) {
        const git = spawnSync("git", args, { cwd: project, encoding: "utf8" });
        if (git.status !== 0)
          throw new Error(`git ${args.join(" ")}: ${git.stderr}`);
      }
      const was = await wd.invoke("hylla_open_project");
      const before =
        "ok" in was
          ? ((was.ok as { project?: string } | null)?.project ?? null)
          : null;
      const opened = await wd.invoke("hylla_open_project_set", {
        dir: project,
        chosen: true,
      });
      if (!("ok" in opened))
        throw new Error(`open project: ${JSON.stringify(opened.err)}`);
      try {
        const card = mint("attachments-folder", ["developer"]);
        await openCard(card.id);
        await typeKeys("see [[");
        await wd.click(
          await wd.until("the File tab", () =>
            wd.find('[data-link-picker] [data-link-mode-tab="file"]'),
          ),
        );
        await wd.until("the File tab chosen", () =>
          wd.run<boolean | null>(
            `return document.querySelector('[data-link-picker]')?.getAttribute("data-link-mode") === "file" || null;`,
          ),
        );
        const query = '[data-link-picker] [role="combobox"]';
        await wd.type(
          await wd.until("the query", () => wd.find(query)),
          "realapp-sketch",
        );
        const row = await wd.until(
          "the saved file, offered and chosen",
          () =>
            wd.run<string | null>(
              `const q = document.querySelector(arguments[0]);
               const o = q && document.getElementById(q.getAttribute("aria-activedescendant") ?? "");
               return o && o.textContent.includes(arguments[1]) ? o.textContent : null;`,
              query,
              name,
            ),
          30_000,
        );
        expect(row).toContain(".hylla/attachments");
        await shot("attachments-folder-1-offered");
        expect(await axe(FORM, null)).toEqual([]);

        await key("\r", KVK_RETURN);
        const chooser = await wd.until(
          "the line chooser",
          () =>
            wd.run<string | null>(
              `const p = document.querySelector('[data-link-picker]');
               const f = [...(p?.querySelectorAll("fieldset") ?? [])].find((x) => (x.textContent ?? "").includes("Lines of"));
               const refused = p?.querySelector('[role="alert"]');
               return f ? f.textContent : refused ? refused.textContent : null;`,
            ),
          30_000,
        );
        expect(chooser).toContain(`Lines of ${name}`);
        expect(chooser).not.toContain("Copied in");
        await shot("attachments-folder-2-chooser");
        await wd.click(
          await wd.until("Link these lines", () =>
            wd
              .run<string | null>(
                `const b = [...document.querySelectorAll('[data-link-picker] button')].find((x) => x.textContent.trim() === "Link these lines");
               if (!b) return null;
               b.setAttribute("data-realapp-link", "");
               return true;`,
              )
              .then((found) => (found ? wd.find("[data-realapp-link]") : null)),
          ),
        );
        await wd.until("the link in the box", async () =>
          (await boxValue())?.startsWith(`see ${name}`) ? true : null,
        );
        await send();
        const shown = await wd.until(
          "the comment, its file link drawn",
          () =>
            wd.run<string | null>(
              `const e = [...document.querySelectorAll(arguments[0] + ' [data-entry-id]')]
                 .find((x) => (x.textContent ?? "").includes(arguments[1]));
               return e?.querySelector('a[data-hylla-ref="file"]')?.textContent ?? null;`,
              DETAIL,
              name,
            ),
          30_000,
        );
        expect(shown).toContain(name);
        await shot("attachments-folder-3-sent");
        expect(await axe(DETAIL)).toEqual([]);

        const read = await cardRead(card.id);
        const comment = read.comments.find((c) => c.body.startsWith("see "));
        expect(comment?.body).toBe(`see [${name}](./ref/r1)`);
        expect(comment?.links).toEqual([
          { key: "r1", target: expect.objectContaining({ kind: "file" }) },
        ]);
      } finally {
        if (before !== null)
          await wd.invoke("hylla_open_project_set", {
            dir: before,
            chosen: true,
          });
      }
    }, 240_000);
  },
);
