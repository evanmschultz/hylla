import { mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import { WebDriver, WebDriverProtocolError } from "./webdriver";

/**
 * THE PERSON WRITES ON THE BOARD IN THE REAL DESKTOP APP (DL-540 item 3,
 * DL-532 item 3): a new card made with a file, and a comment with a file on
 * it, both through the one composer and its "+", over the real IPC. Each file
 * lands in the project's attachments folder on disk, and the card shows it
 * with the creation or the comment it came with, its time and its folder.
 *
 * Opt-in, as every test that opens a window is (`board.test.ts`):
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 *
 * The app alone: nobody else writes on its board, and every test runs with
 * nothing more than the window.
 *
 * The folder the app works in is made a git repository's root, so the file
 * has a declared place to go; the app's data is the lane's throwaway data.
 */

/** WebDriver's keys, as its key actions name them. */
const ENTER = "";
const ESCAPE = "";
const SPACE = "";
const ARROW_UP = "";
const ARROW_DOWN = "";
/** Recipients long enough to be cut short on the label line. */
const LONG_NAMES = [
  "builder-with-a-long-name-for-the-line",
  "planner-with-another-long-name",
];
/** AppKit's virtual key for Tab. */
const KVK_TAB = 48;
/** Where the app writes AppKit's report on a native key. */
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-compose-native-${process.pid}.json`,
);

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

/** A one-pixel PNG, as a person's screenshot would be, only smaller. */
const PNG_HEX =
  "89504e470d0a1a0a0000000d4948445200000001000000010806000000" +
  "1f15c4890000000d49444154789c6360f8cfc0f01f0005000201e2b7e3" +
  "a10000000049454e44ae426082";

describe.skipIf(WEBDRIVER === undefined)(
  "the person writes on the board in the real desktop app",
  () => {
    let wd: WebDriver;
    let project = "";
    let recipientCardToClear: string | null = null;

    /** A saved board draft is adopted when the composer opens, including its recipients. */
    async function seedRecipients(cardId: string, to: string[]): Promise<void> {
      const read = await wd.invoke("hylla_draft_get", {
        request: { card_id: cardId },
      });
      if (!("ok" in read))
        throw new Error(`draft_get: ${JSON.stringify(read)}`);
      const before = read.ok as { version: string } | null;
      const saved = await wd.invoke("hylla_draft_save", {
        request: {
          card_id: cardId,
          text: "",
          to,
          links: [],
          base: before?.version ?? null,
        },
      });
      if (
        !("ok" in saved) ||
        (saved.ok as { outcome: string }).outcome !== "saved"
      ) {
        throw new Error(`draft_save: ${JSON.stringify(saved)}`);
      }
      recipientCardToClear = cardId;
    }
    let madeCardCreated = false;
    const stamp = Date.now().toString(36);
    // Named for this run: the app keeps a file an earlier run saved under the
    // same name, and saves this one beside it under another.
    const made = `made-${stamp}.png`;
    const saw = `saw-${stamp}.png`;

    async function shot(name: string): Promise<void> {
      if (!SHOTS) return;
      mkdirSync(SHOTS, { recursive: true });
      writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
    }

    /** Keeps what was measured beside the screenshot of the same name. */
    function note(name: string, measured: unknown): void {
      if (!SHOTS) return;
      mkdirSync(SHOTS, { recursive: true });
      writeFileSync(
        path.join(SHOTS, `${name}.json`),
        JSON.stringify(measured, null, 2),
      );
    }

    /** Clicks the first element `css` finds, once there is one. */
    async function press(what: string, css: string): Promise<void> {
      await wd.click(await wd.until(what, () => wd.find(css)));
    }

    /**
     * Marks the button named `words`, or whose words they are, so it can be
     * found: a button whose words are short is named in full.
     */
    async function button(words: string, within = "body"): Promise<string> {
      return wd.until(`the ${words} button`, () =>
        wd
          .run<boolean>(
            `const b = [...document.querySelectorAll(arguments[0] + " button")]
               .find((x) => (x.getAttribute("aria-label") ?? x.textContent ?? "").trim() === arguments[1]);
             document.querySelectorAll("[data-realapp-button]").forEach((x) => x.removeAttribute("data-realapp-button"));
             b?.setAttribute("data-realapp-button", "");
             return b !== undefined;`,
            within,
            words,
          )
          .then((found) => (found ? wd.find("[data-realapp-button]") : null)),
      );
    }

    /** A paste of a PNG named `name` into the text box `css` finds. */
    async function pastePicture(css: string, name: string): Promise<void> {
      await wd.run(
        `const hex = arguments[1];
         const bytes = new Uint8Array(hex.match(/../g).map((h) => parseInt(h, 16)));
         const file = new File([bytes], arguments[2], { type: "image/png" });
         const paste = new Event("paste", { bubbles: true, cancelable: true });
         Object.defineProperty(paste, "clipboardData", { value: { files: [file], types: ["Files"] } });
         document.querySelector(arguments[0]).dispatchEvent(paste);
         return true;`,
        css,
        PNG_HEX,
        name,
      );
    }

    async function axe(selector: string): Promise<unknown[]> {
      const require = createRequire(import.meta.url);
      const source = readFileSync(
        require.resolve("axe-core/axe.min.js"),
        "utf8",
      );
      await wd.run(`${source}; return true;`);
      return wd.runAsync<unknown[]>(
        `const done = arguments[arguments.length - 1];
         window.axe.run(document.querySelector(arguments[0]), { runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"] })
           .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
           .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
        selector,
      );
    }

    /**
     * Presses a button as a keyboard reaches it: focus brings it into view,
     * then it is pressed. Not the driver's own click, which scrolls it into
     * view at a time of its own, so what the page does after is raced.
     */
    async function pressByKeyboard(css: string): Promise<void> {
      await wd.until(css, () => wd.find(css));
      await wd.run(
        `const b = document.querySelector(arguments[0]);
         b.focus();
         b.click();
         return true;`,
        css,
      );
    }

    /**
     * A real Tab, through AppKit: the driver's own keys are page events,
     * which never move focus. AppKit's carries no Shift.
     */
    async function tab(): Promise<void> {
      await wd.nativeInput(NATIVE_REPORT, {
        kind: "key",
        chars: "\t",
        key_code: KVK_TAB,
        window: "main",
      });
    }

    /**
     * Leaves the pinned box as the next test expects it, whatever a failed
     * one left: shown as written, empty, with no refusal over it.
     */
    async function leaveBox(form: string): Promise<void> {
      // Each try shows the text as written, empties it as the editor deletes
      // a selection, and dismisses a refusal, until all of that has held.
      await wd.until("the box left empty", () =>
        wd.run<true | null>(
          `const form = document.querySelector(arguments[0]);
           const box = form?.querySelector("textarea");
           if (!form || !box) return true;
           form.querySelector('fieldset[data-markdown-view] button[aria-label="Raw"][aria-pressed="false"]')?.click();
           form.querySelector('button[aria-label="Dismiss this error"]')?.click();
           if (box.value !== "" && !box.hidden) {
             box.focus();
             box.select();
             document.execCommand("delete");
           }
           return box.value === "" && !box.hidden && form.querySelector("[data-composer-alerts] [role=alert]") === null ? true : null;`,
          form,
        ),
      );
    }

    /** Each history step gets one Back; only its observed result permits another. */
    async function returnToBoard(): Promise<void> {
      const deadline = Date.now() + 30_000;
      let backingFrom: string | null = null;
      for (;;) {
        const state = await wd.run<{
          detailId: string | null;
          detailOpen: boolean;
          newCard: boolean;
          modals: string[];
          stripVisible: boolean;
          tilesVisible: boolean;
          emptyVisible: boolean;
        }>(
          `const visible = (el) => {
             if (!el || el.closest('[hidden], [aria-hidden="true"]')) return false;
             const r = el.getBoundingClientRect();
             return r.width > 0 && r.height > 0 && getComputedStyle(el).visibility === "visible";
           };
           const strip = document.querySelector('[data-board-page] [data-column-strip]');
           return {
             detailId: document.querySelector('[data-testid="kanban-card-detail"]')?.dataset.cardId ?? null,
             detailOpen: document.querySelector('[data-testid="kanban-card-detail"]') !== null,
             newCard: document.querySelector('[data-testid="kanban-new-card"]') !== null,
             modals: [...document.querySelectorAll('[role="dialog"], [role="alertdialog"], [aria-modal="true"]')].filter(visible).map((el) => el.outerHTML),
             stripVisible: visible(strip),
             tilesVisible: strip !== null && [...strip.querySelectorAll('[data-board-card-id]')].some(visible),
             emptyVisible: visible(document.querySelector('[data-empty-board]')),
           };`,
        );
        if (state.modals.length > 0)
          throw new Error(
            `board cleanup found an unknown modal: ${JSON.stringify(state)}`,
          );
        if (
          !state.detailOpen &&
          !state.newCard &&
          ((state.stripVisible && state.tilesVisible) ||
            (!madeCardCreated && state.emptyVisible))
        )
          return;
        if (Date.now() >= deadline)
          throw new Error(
            `board cleanup: not within 30000 ms: ${JSON.stringify(state)}`,
          );
        const step = state.newCard ? "new-card" : state.detailId;
        if (step !== null && step !== backingFrom) {
          const back = await wd.find('[data-testid="kanban-card-back"]');
          if (back !== null) {
            backingFrom = step;
            await wd.click(back);
          }
        }
        await new Promise((resolve) => setTimeout(resolve, 250));
      }
    }

    async function findMarkScroll(title: string): Promise<string | null> {
      const found = await wd.run<boolean>(
        `document.querySelectorAll("[data-realapp-fit]").forEach((x) => x.removeAttribute("data-realapp-fit"));
         const b = [...document.querySelectorAll("[data-board-card-id]")]
           .find((x) => (x.textContent ?? "").includes(arguments[0]));
         b?.scrollIntoView({ block: "center" });
         b?.setAttribute("data-realapp-fit", "");
         return b !== undefined;`,
        title,
      );
      return found ? wd.find("[data-realapp-fit]") : null;
    }

    async function openBoardCard(
      title: string,
      afterFind?: (opener: string) => Promise<void>,
    ): Promise<void> {
      let cardId: string | null = null;
      try {
        await wd.findAndClick(
          "the card on the board",
          () => findMarkScroll(title),
          async (opener) => {
            cardId = await wd.run<string | null>(
              `return document.querySelector("[data-realapp-fit]")?.getAttribute("data-board-card-id") ?? null;`,
            );
            expect(cardId, "the card has its exact board id").toBeTruthy();
            await afterFind?.(opener);
          },
        );
      } catch (error) {
        try {
          const state = await wd.run(
            `return {
             title: arguments[0],
             board: [...document.querySelectorAll("[data-board-page] [data-column-strip]")].map((b) => ({ hidden: b.closest('[aria-hidden="true"], [hidden]') !== null, rect: { width: b.getBoundingClientRect().width, height: b.getBoundingClientRect().height }, text: b.textContent })),
             detail: document.querySelector('[data-testid="kanban-card-detail"]')?.dataset.cardId ?? null,
             cards: [...document.querySelectorAll("[data-board-card-id]")].map((b) => ({ id: b.getAttribute("data-board-card-id"), text: b.textContent })),
             search: document.querySelector('[data-testid="kanban-search-close"]') !== null,
             filters: document.querySelector('[data-testid="kanban-filters-toggle"]')?.getAttribute("aria-expanded") ?? null,
             alerts: [...document.querySelectorAll('[role="alert"]')].map((a) => a.textContent),
           };`,
            title,
          );
          console.info("compose card-open failure", state);
          note("compose-card-open-failure", state);
          await shot("compose-card-open-failure");
        } catch (diagnosticError) {
          console.info("compose card-open diagnostic failed", diagnosticError);
        }
        throw error;
      }
      await wd.until("the exact card detail", async () =>
        (await wd.run<string | null>(
          `return document.querySelector('[data-testid="kanban-card-detail"]')?.dataset.cardId ?? null;`,
        )) === cardId
          ? true
          : null,
      );
    }

    /** A successful toggle is never repeated while its new state draws. */
    async function unfoldComment(form: string): Promise<void> {
      const css = `${form} [data-testid="composer-fold"]`;
      const deadline = Date.now() + 30_000;
      let clicked = false;
      for (;;) {
        const expanded = await wd.run<string | null>(
          `return document.querySelector(arguments[0])?.getAttribute("aria-expanded") ?? null;`,
          css,
        );
        if (expanded === "true") return;
        if (expanded !== null && expanded !== "false") {
          throw new Error(`invalid comment fold state: ${expanded}`);
        }
        if (expanded === "false" && !clicked) {
          try {
            const fold = await wd.find(css);
            if (fold !== null) {
              await wd.click(fold);
              clicked = true;
            }
          } catch (error) {
            if (
              !(error instanceof WebDriverProtocolError) ||
              error.code !== "stale element reference"
            )
              throw error;
          }
        }
        if (Date.now() > deadline) {
          throw new Error("the comment box unfolded: not within 30000 ms");
        }
        await new Promise((resolve) => setTimeout(resolve, 250));
      }
    }

    /** Opens the card the first test made, its pinned box unfolded. */
    async function openMadeCard(): Promise<void> {
      await openBoardCard(`Made in the real app ${stamp}`);
      // The card folds its parts once its thread loads, so a fold read
      // before that may change under the test. Card
      // card-detail-fold-flash-before-thread-loads-2026-11-09.
      await wd.until("the card's thread loaded", async () =>
        (await wd.run<boolean>(
          `return document.querySelector('[data-testid="kanban-card-detail"]')?.getAttribute('data-thread-loaded') === 'true';`,
        ))
          ? true
          : null,
      );
      await unfoldComment('[data-testid="kanban-comment-form"]');
    }

    /**
     * Waits for the pinned area to settle: a refusal is fitted, and a box
     * grown, over frames of their own, more of them on a loaded machine.
     * Settled is the same layout two frames apart.
     */
    async function settled(form: string): Promise<void> {
      const layout = () =>
        wd.runAsync<string>(
          `const done = arguments[arguments.length - 1];
           requestAnimationFrame(() => requestAnimationFrame(() => {
             const form = document.querySelector(arguments[0]);
             const area = form.closest("[data-card-dock]");
             done([form.getBoundingClientRect().height, area.clientHeight, area.scrollHeight, area.scrollTop].join("/"));
           }));`,
          form,
        );
      let was = await layout();
      await wd.until("the pinned area settled", async () => {
        const now = await layout();
        const same = now === was;
        was = now;
        return same ? true : null;
      });
    }

    /**
     * How much of who the pinned box goes to and Send shows inside the pinned
     * area, px, once it has settled, with what the box or its preview takes
     * and where the area is scrolled. Who it goes to is the "To" row, or the
     * label line's button where the row is folded into it (DL-641). While the
     * box has focus, how much of the line being typed shows clear of what is
     * held over it.
     */
    async function pinnedSight(form: string): Promise<{
      toSeen: number;
      toHeight: number;
      /** `row` or `line`: how who it goes to is drawn. */
      toWho: string;
      typedSeen: number;
      typedHeight: number;
      /** The refusal's title, where one shows. */
      saidSeen: number;
      saidHeight: number;
      sendSeen: number;
      sendHeight: number;
      /**
       * The Rendered / Raw switch: how much of it shows, 0 where any of it
       * runs past the area's sides.
       */
      switchSeen: number;
      switchHeight: number;
      /** `head` or `send`: the line the switch is on. */
      switchOn: string;
      scrollTop: number;
      shown: { height: number; maxHeight: string; kind: string };
    }> {
      await settled(form);
      return wd.runAsync(
        `const done = arguments[arguments.length - 1];
         requestAnimationFrame(() => requestAnimationFrame(() => {
           const form = document.querySelector(arguments[0]);
           const area = form.closest("[data-card-dock]");
           const a = area.getBoundingClientRect();
           const top = a.top + area.clientTop;
           const bottom = top + area.clientHeight;
           const seen = (el) => {
             const r = el.getBoundingClientRect();
             return { seen: Math.max(0, Math.min(r.bottom, bottom) - Math.max(r.top, top)), height: r.height };
           };
           const drawn = (el) => el !== null && el.offsetHeight > 0;
           const row = form.querySelector("[data-composer-to]");
           const line = form.querySelector('[data-testid="composer-to-line"]');
           const who = drawn(row) ? row : drawn(line) ? line : null;
           const to = who === null ? { seen: 0, height: 0 } : seen(who);
           const box = form.querySelector("textarea");
           const style = getComputedStyle(box);
           const lh = Number.parseFloat(style.lineHeight);
           const lineTop = box.getBoundingClientRect().bottom - Number.parseFloat(style.paddingBottom) - lh;
           const heldFoot = Math.max(top, ...[...form.querySelectorAll("[data-composer-held]")].filter(drawn).map((e) => e.getBoundingClientRect().bottom));
           const typedSeen = drawn(box)
             ? Math.max(0, Math.min(lineTop + lh, bottom) - Math.max(lineTop, heldFoot))
             : 0;
           const title = form.querySelector('[data-composer-alerts] [data-slot="alert-title"]');
           const said = title === null ? { seen: 0, height: 0 } : seen(title);
           const send = seen(form.querySelector('[data-composer-send-row] button[type="submit"]'));
           const sw = form.querySelector("fieldset[data-markdown-view]");
           const across = (el) => { const r = el.getBoundingClientRect(); return r.left >= a.left + area.clientLeft - 0.5 && r.right <= a.left + area.clientLeft + area.clientWidth + 0.5; };
           const swSeen = drawn(sw) && across(sw) ? seen(sw) : { seen: 0, height: drawn(sw) ? sw.getBoundingClientRect().height : 0 };
           const swOn = sw === null ? "none" : sw.closest("[data-composer-head]") ? "head" : sw.closest("[data-composer-send-row]") ? "send" : "elsewhere";
           const preview = form.querySelector('section[aria-label^="Preview of"]');
           const el = preview ?? form.querySelector("textarea");
           const r = (el) => { if (!el) return null; const b = el.getBoundingClientRect(); return { top: Math.round(b.top - top), bottom: Math.round(b.bottom - top), height: Math.round(b.height) }; };
           done({
             area: { height: area.clientHeight, scrollHeight: area.scrollHeight },
             children: [...form.querySelectorAll('[data-composer-head], [data-composer-send-row]')].map(e => ({ text: e.textContent, rect: r(e), children: [...e.children].map(c => ({ text: c.textContent, rect: r(c), children: [...c.children].map(d => ({ text: d.textContent, rect: r(d) })) })) })),
             held: [...form.querySelectorAll("[data-composer-held]")].map((e) => e.hasAttribute("data-composer-top") ? "top" : "row"),
             rects: { head: r(form.querySelector("[data-composer-head]")), to: r(form.querySelector("[data-composer-to]")), box: r(form.querySelector("textarea")), preview: r(form.querySelector('section[aria-label^="Preview of"]')), send: r(form.querySelector('[data-composer-send-row]')) },
             toSeen: to.seen, toHeight: to.height,
             toWho: who === row ? "row" : who === line ? "line" : "none",
             typedSeen: Math.round(typedSeen * 100) / 100, typedHeight: lh,
             saidSeen: said.seen, saidHeight: said.height,
             sendSeen: send.seen, sendHeight: send.height,
             switchSeen: swSeen.seen, switchHeight: swSeen.height, switchOn: swOn,
             scrollTop: area.scrollTop,
             shown: { height: el.getBoundingClientRect().height, maxHeight: getComputedStyle(el).maxHeight, kind: preview ? "preview" : "box" },
           });
         }));`,
        form,
      );
    }

    /** Waits for the open list's own animation to end, as it is seen still. */
    async function menuSettled(): Promise<void> {
      await wd.until("the list, settled", () =>
        wd.runAsync<true | null>(
          `const done = arguments[arguments.length - 1];
           const menu = document.querySelector('[role="menu"]');
           if (menu === null) { done(null); return; }
           Promise.all(menu.getAnimations({ subtree: true }).map((a) => a.finished))
             .then(() => requestAnimationFrame(() => requestAnimationFrame(() =>
               done(menu.getAnimations({ subtree: true }).length === 0 ? true : null))))
             .catch(() => done(null));`,
        ),
      );
    }

    /** Whole routing words must be painted inside the button and the dock. */
    async function lineShows(): Promise<{
      text: string;
      words: string;
      fragments: { left: number; right: number; top: number; bottom: number }[];
      clipped: number;
      inside: boolean;
    }> {
      return wd.run(
        `const b = document.querySelector('[data-testid="kanban-comment-form"] [data-testid="composer-to-line"]');
         const words = b.querySelector("[data-composer-to-words]");
         const area = b.closest("[data-card-dock]");
         const a = area.getBoundingClientRect();
         const r = b.getBoundingClientRect();
         const range = document.createRange();
         range.selectNodeContents(words);
         const fragments = [...range.getClientRects()].map(f => ({ left: f.left, right: f.right, top: f.top, bottom: f.bottom }));
         const left = Math.max(r.left, a.left + area.clientLeft);
         const right = Math.min(r.right, a.left + area.clientLeft + area.clientWidth);
         const region = b.closest('[data-composer-recipient-scroll]');
         const viewport = region.getBoundingClientRect();
         return {
           text: b.textContent,
           words: words.textContent,
           fragments,
           clipped: fragments.filter(f => f.left < left - 0.5 || f.right > right + 0.5).length,
           inside: viewport.left >= a.left - 0.5 && viewport.right <= a.right + 0.5 && viewport.top >= a.top - 0.5 && viewport.bottom <= a.bottom + 0.5,
         };`,
      );
    }

    function expectWholeNamesSeen(
      shows: Awaited<ReturnType<typeof lineShows>>,
      names: readonly string[],
    ): void {
      const said = JSON.stringify(shows);
      const whole = `To ${names.join(", ").replace(/, ([^,]*)$/, " and $1")}`;
      expect(shows.words, said).toBe(whole);
      expect(shows.text, said).toBe(whole);
      expect(shows.fragments.length, said).toBeGreaterThan(0);
      expect(shows.clipped, said).toBe(0);
      expect(shows.inside, said).toBe(true);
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
      const dir = await wd.invoke("workspace_current_dir");
      if (!("ok" in dir) || typeof dir.ok !== "string") {
        throw new Error(
          `the app names no working folder: ${JSON.stringify(dir)}`,
        );
      }
      project = dir.ok;
      // A repository's root, so new files have a declared place to go. A new
      // repository sends no event: the app offers its folder again when the
      // window comes back, raised in the page so the real window never takes
      // the developer's keyboard.
      mkdirSync(path.join(project, ".git"), { recursive: true });
      const want = realpathSync(project);
      await wd.until(
        "the folder opened as the project",
        async () => {
          await wd.run(
            "window.dispatchEvent(new Event('focus')); return true;",
          );
          const open = await wd.invoke("hylla_open_project");
          return "ok" in open &&
            (open.ok as { project?: string } | null)?.project === want
            ? true
            : null;
        },
        20_000,
      );
      // The board, where it lives: the Hylla sidebar's Board tab.
      if (!(await wd.find("[data-board-page]"))) {
        await wd.click(await wd.hyllaTab("Board"));
        await wd.until("the board", () => wd.find("[data-board-page]"));
      }
      // The board itself: a card left open is gone back from, card by card,
      // as a person does (‹ is history back, DL-607).
      const shownCard = () =>
        wd.run<string | null>(
          `return document.querySelector('[data-testid="kanban-card-detail"]')?.dataset.cardId ?? null;`,
        );
      for (let id = await shownCard(); id !== null; id = await shownCard()) {
        await press("Back", '[data-testid="kanban-card-back"]');
        const was = id;
        await wd.until("that card gone back from", async () =>
          (await shownCard()) !== was ? true : null,
        );
      }
      // A search left open holds the header's row: closed, New card is back.
      if (await wd.find('[data-testid="kanban-search-close"]'))
        await press("Close search", '[data-testid="kanban-search-close"]');
    }, 60_000);

    // Vitest runs this after a failed body or its finally, and reports hook errors
    // alongside the original failure. Box, size and theme cleanup cannot skip Back.
    afterEach(async () => {
      await returnToBoard();
      if (recipientCardToClear !== null) {
        await seedRecipients(recipientCardToClear, []);
        await openMadeCard();
        await wd.until("the fixture draft cleared", async () =>
          (await wd.run<string | null>(
            `return document.querySelector('[data-testid="kanban-comment-form"] textarea')?.value ?? null;`,
          )) === ""
            ? true
            : null,
        );
        await returnToBoard();
        recipientCardToClear = null;
      }
    }, 60_000);

    afterAll(async () => {
      await wd?.close();
    });

    it("returns from an unfinished new card to the empty board", async () => {
      await press("New card", '[data-testid="kanban-new-card-open"]');
      await wd.until("the unfinished new card", () =>
        wd.find('[data-testid="kanban-new-card-form"]'),
      );
      try {
        await returnToBoard();
      } finally {
        if (await wd.find('[data-testid="kanban-new-card"]'))
          await press(
            "Back from the unfinished card",
            '[data-testid="kanban-card-back"]',
          );
      }
    }, 120_000);

    it("makes a card with a file, and the card shows the file it was made with", async () => {
      const title = `Made in the real app ${stamp}`;
      await press("New card", '[data-testid="kanban-new-card-open"]');
      await wd.until("the new card form", () =>
        wd.find('[data-testid="kanban-new-card-form"]'),
      );
      const form = '[data-testid="kanban-new-card-form"]';
      await wd.type(
        await wd.until("the title", () => wd.find(`${form} input`)),
        title,
      );
      await wd.type(
        await wd.until("the Details box", () => wd.find(`${form} textarea`)),
        "Made by the **person**, with a picture.",
      );
      await wd.until("where files go", async () => {
        const place = await wd.run<string>(
          `return document.querySelector(arguments[0] + ' [data-testid="add-files-place"]')?.textContent ?? "";`,
          form,
        );
        return place.startsWith("Saves to") ? place : null;
      });
      await pastePicture(`${form} textarea`, made);
      await wd.until("the file waiting to go", async () =>
        (
          await wd.run<string>(
            `return document.querySelector('[data-testid="kanban-new-card-files"]')?.textContent ?? "";`,
          )
        ).includes(made)
          ? true
          : null,
      );
      const saved = path.join(project, ".hylla", "attachments", made);
      expect(readFileSync(saved).toString("hex")).toBe(PNG_HEX);
      await shot("compose-1-new-card");
      expect(await axe('[data-testid="kanban-new-card"]')).toEqual([]);

      await wd.click(await button("Create card", form));
      await wd.until("the card made", async () =>
        (await wd.run<string>(
          `return document.querySelector('[data-testid="kanban-notice"]')?.textContent ?? "";`,
        )) === `Created “${title}”.`
          ? true
          : null,
      );
      madeCardCreated = true;
      await openBoardCard(title, async () => {
        await shot("compose-2-board-after-create");
      });
      const animations = await wd.run(
        `return document.getAnimations().map((animation) => {
           const timing = animation.effect?.getTiming();
           const target = animation.effect?.target;
           return {
             animationName: animation.animationName ?? null,
             id: animation.id,
             playState: animation.playState,
             iterations: timing?.iterations === Infinity ? "Infinity" : timing?.iterations ?? null,
             fill: timing?.fill ?? null,
             target: target instanceof Element ? {
               tag: target.tagName,
               testid: target.getAttribute("data-testid"),
               role: target.getAttribute("role"),
               class: target.getAttribute("class"),
             } : null,
           };
         });`,
      );
      console.info("compose first detail animations", animations);
      note("compose-first-detail-animations", animations);
      const files = await wd.until("the card's own file, drawn", () =>
        wd.run<{ text: string; img: string } | null>(
          `const d = document.querySelector('[data-testid="kanban-card-detail"]');
           const f = d?.querySelector("[data-file-id]");
           const img = f?.querySelector("img")?.getAttribute("src") ?? "";
           return f && img.startsWith("blob:") ? { text: f.textContent ?? "", img } : null;`,
        ),
      );
      expect(files.text).toContain(made);
      expect(files.text).toContain("Saved in");
      expect(files.text).not.toContain("time not recorded");
      expect(files.text).not.toContain("Not opened yet");
      await shot("compose-3-card-made");
    }, 120_000);

    it("comments on the card with a file, and the comment carries it", async () => {
      const form = '[data-testid="kanban-comment-form"]';
      await openMadeCard();
      await wd.type(
        await wd.until("the comment box", () => wd.find(`${form} textarea`)),
        "Here is what I saw.",
      );
      await pastePicture(`${form} textarea`, saw);
      await wd.until("the comment's file waiting", async () =>
        (
          await wd.run<string>(
            `return document.querySelector('[data-testid="kanban-comment-files"]')?.textContent ?? "";`,
          )
        ).includes(saw)
          ? true
          : null,
      );
      await shot("compose-4-comment-before-send");
      await wd.click(await button("Send comment", form));
      const entry = await wd.until("the comment with its file", () =>
        wd.run<{ text: string; img: string } | null>(
          `const e = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
             .find((x) => (x.textContent ?? "").includes("Here is what I saw."));
           const img = e?.querySelector("[data-file-id] img")?.getAttribute("src") ?? "";
           return e && img.startsWith("blob:") ? { text: e.textContent ?? "", img } : null;`,
        ),
      );
      expect(entry.text).toContain(saw);
      expect(entry.text).toContain("Saved in");
      expect(
        readFileSync(path.join(project, ".hylla", "attachments", saw)).toString(
          "hex",
        ),
      ).toBe(PNG_HEX);
      await shot("compose-5-comment-sent");
      expect(await axe('[data-testid="kanban-card-detail"]')).toEqual([]);
      // The comment just sent is in view in the thread, not scrolled off.
      await wd.until("the sent comment in view", async () =>
        (await wd.run<boolean>(
          `const body = document.querySelector('[data-testid="kanban-card-body"]');
           const e = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-entry-id]')]
             .find((x) => (x.textContent ?? "").includes("Here is what I saw."));
           if (!body || !e) return false;
           const b = body.getBoundingClientRect();
           const r = e.getBoundingClientRect();
           return r.top < b.bottom && r.bottom > b.top;`,
        ))
          ? true
          : null,
      );
    }, 120_000);

    it("folds Details and each comment with the one arrow, and says where each file is in the project's words", async () => {
      await openMadeCard();
      const detail = '[data-testid="kanban-card-detail"]';
      // No disclosure triangle anywhere on the card (DL-546 item 1).
      expect(
        await wd.run<number>(
          `return document.querySelectorAll(arguments[0] + " details, " + arguments[0] + " summary").length;`,
          detail,
        ),
      ).toBe(0);
      // Opened here unless the card opened on them: a card opens on its
      // last comment, or its Details with none in the read it opened on
      // (DL-613), and this one's comment was written while it was open.
      const details = await wd.until("the Details arrow", () =>
        wd.run<string | null>(
          `return document.querySelector(arguments[0] + ' button[aria-label$=" details"]')?.getAttribute("aria-expanded") ?? null;`,
          detail,
        ),
      );
      if (details === "false")
        await press(
          "the Details arrow",
          `${detail} button[aria-label="Show details"]`,
        );
      await wd.until("the card's Details, shown", async () =>
        (await wd.run<boolean>(
          `const t = [...document.querySelectorAll(arguments[0] + " [data-fold-body]")]
             .find((x) => (x.textContent ?? "").includes("Made by the"));
           return t !== undefined && !t.closest("[hidden]");`,
          detail,
        ))
          ? true
          : null,
      );
      const files = await wd.run<string>(
        `return [...document.querySelectorAll(arguments[0] + " section")]
           .find((s) => (s.textContent ?? "").startsWith("Linked files"))?.textContent ?? "";`,
        detail,
      );
      expect(files).toContain("The board keeps no copy.");
      expect(files).not.toContain("Nothing is copied");
      // Where it was saved, from the project's name, never the full path.
      expect(files).toMatch(/Saved in [^/][^ ]*\/\.hylla\/attachments/);
      await shot("compose-6-details-open");

      const folded = await wd.run<string | null>(
        `const e = [...document.querySelectorAll(arguments[0] + " [data-entry-id]")]
           .find((x) => (x.textContent ?? "").includes("Here is what I saw."));
         const arrow = e?.querySelector('button[aria-label^="Hide comment by"]');
         if (!arrow) return null;
         arrow.setAttribute("data-realapp-fold", "");
         return arrow.getAttribute("aria-expanded");`,
        detail,
      );
      expect(folded).toBe("true");
      await press("the comment's arrow", "[data-realapp-fold]");
      await wd.until("the comment folded", async () =>
        (await wd.run<boolean>(
          `const a = document.querySelector("[data-realapp-fold]");
           const e = a?.closest("[data-entry-id]");
           const words = [...(e?.querySelectorAll("p") ?? [])]
             .find((p) => (p.textContent ?? "").includes("Here is what I saw."));
           return a?.getAttribute("aria-expanded") === "false" && words?.closest("[hidden]") != null;`,
        ))
          ? true
          : null,
      );
      await shot("compose-7-comment-folded");
      expect(await axe(detail)).toEqual([]);
    }, 120_000);

    it("opens the same card after a real column filter remounts its board button", async () => {
      const search = '[data-testid="kanban-search-close"]';
      const column = '[data-testid="kanban-filter-column"]';
      const options = '[role="listbox"] [role="option"]';
      let cardId: string | null = null;
      const showColumnPicker = async () => {
        const expanded = await wd.run<string | null>(
          `return document.querySelector('[data-testid="kanban-filters-toggle"]')?.getAttribute("aria-expanded") ?? null;`,
        );
        expect(expanded, "the search has an options dialog trigger").toMatch(
          /^(true|false)$/,
        );
        if (expanded === "false")
          await press(
            "Sort and filter",
            '[data-testid="kanban-filters-toggle"]',
          );
        await press("Column", column);
        await wd.until("the declared column options", () => wd.find(options));
      };
      const chooseColumn = async (label: string) => {
        const found = await wd.run<boolean>(
          `document.querySelectorAll("[data-realapp-column-option]").forEach((x) => x.removeAttribute("data-realapp-column-option"));
           const option = [...document.querySelectorAll(arguments[0])]
             .find((x) => x.textContent.trim() === arguments[1]);
           option?.setAttribute("data-realapp-column-option", "");
           return option !== undefined;`,
          options,
          label,
        );
        expect(found, `the declared column option ${label}`).toBe(true);
        await press(label, "[data-realapp-column-option]");
        await wd.until("the column picker closed", async () =>
          (await wd.find('[role="listbox"]')) === null ? true : null,
        );
        await press(
          "Close options",
          '[data-testid="kanban-options-dialog"] [data-slot="dialog-close"]',
        );
        await wd.until("the options dialog closed", async () =>
          (await wd.find('[data-testid="kanban-options-dialog"]')) === null
            ? true
            : null,
        );
      };
      try {
        await openBoardCard(
          `Made in the real app ${stamp}`,
          async (oldHandle) => {
            const card = await wd.run<{
              id: string | null;
              column: string | null;
              label: string | null;
            }>(
              `const b = document.querySelector("[data-realapp-fit]");
             window.__realappRemountOriginal = b;
             const column = b?.closest("[data-column]");
             return {
               id: b?.getAttribute("data-board-card-id") ?? null,
               column: column?.getAttribute("data-column") ?? null,
               label: column?.querySelector("[data-column-label]")?.textContent.trim() ?? null,
             };`,
            );
            expect(
              card.id,
              "the created card has its exact board id",
            ).toBeTruthy();
            expect(
              card.column,
              "the card belongs to an actual column",
            ).toBeTruthy();
            expect(
              card.label,
              "the actual column has its declared label",
            ).toBeTruthy();
            cardId = card.id;
            const target = `[data-board-card-id=${JSON.stringify(card.id)}]`;
            await press("Search", '[data-testid="kanban-search-open"]');
            await showColumnPicker();
            const labels = await wd.run<string[]>(
              `return [...document.querySelectorAll(arguments[0])].map((x) => x.textContent.trim());`,
              options,
            );
            expect(labels).toContain("All columns");
            expect(labels).toContain(card.label);
            const different = labels.find(
              (label) => label !== "All columns" && label !== card.label,
            );
            expect(
              different,
              "a different declared column is offered",
            ).toBeDefined();
            if (!different)
              throw new Error("no different declared column is offered");
            await chooseColumn(different);
            await wd.until(
              "the exact card absent under the other column",
              async () => ((await wd.find(target)) === null ? true : null),
            );
            await showColumnPicker();
            await chooseColumn("All columns");
            const freshHandle = await wd.until("the exact card remounted", () =>
              wd.find(target),
            );
            expect(
              await wd.run<boolean>(
                `return window.__realappRemountOriginal?.isConnected === false;`,
              ),
              "the product detached the original card node",
            ).toBe(true);
            await wd.run(
              `window.__realappBeforeSearchClose = document.querySelector(arguments[0]);`,
              target,
            );
            await press("Close search", search);
            await wd.until("the normal board header", () =>
              wd.find('[data-testid="kanban-new-card-open"]'),
            );
            expect(
              await wd.find(target),
              "the same card remains on the normal board",
            ).not.toBeNull();
            const connectivity = await wd.run(
              `return {
               originalConnected: window.__realappRemountOriginal?.isConnected,
               beforeCloseConnected: window.__realappBeforeSearchClose?.isConnected,
               sameNode: window.__realappBeforeSearchClose === document.querySelector(arguments[0]),
             };`,
              target,
            );
            console.info(
              "compose-card-remount after Search close",
              connectivity,
            );
            note("compose-card-remount", {
              ...card,
              oldHandle,
              freshHandle,
              different,
              connectivity,
            });
          },
        );
        await wd.until("the remounted card opened", () =>
          wd.find('[data-testid="kanban-card-detail"]'),
        );
        expect(
          await wd.run<string | null>(
            `return document.querySelector('[data-testid="kanban-card-detail"]')?.dataset.cardId ?? null;`,
          ),
          "the opened detail belongs to the same created card",
        ).toBe(cardId);
      } finally {
        try {
          if (await wd.find(search)) {
            if (await wd.find('[role="listbox"]')) await wd.press(ESCAPE);
            await showColumnPicker();
            await chooseColumn("All columns");
          }
        } finally {
          try {
            if (await wd.find(search)) await press("Close search", search);
          } finally {
            await wd.run(
              `delete window.__realappRemountOriginal;
               delete window.__realappBeforeSearchClose;
               return true;`,
            );
          }
        }
      }
    }, 120_000);

    // The ruling on the pinned box (card d664bda3): at the smallest window
    // the "To" row stays in sight, and a refusal, the text and Send are
    // fitted round it (`fitPinned`). The Rendered / Raw switch shares the
    // label's line, so it must add no height there: a second line pushed the
    // row down and showed less of it.
    it("at 420x280, with a long send error, the Rendered / Raw switch adds no height to the pinned box", async () => {
      const form = '[data-testid="kanban-comment-form"]';
      const was = await wd.size();
      try {
        await wd.setSize(420, 280);
        const title = `Made in the real app ${stamp}`;
        // Names no one here is called, kept as picked on this device, as a
        // draft picked for sessions since gone keeps them: the desktop
        // refuses the send, at length, and keeps the text. A typed `@name`
        // is plain text and refuses nothing (DL-681 item 2).
        const names = [
          "alpha-reviewer",
          "bravo-builder",
          "charlie-planner",
          "delta-tester",
          "echo-auditor",
          "foxtrot-checker",
          "golf-designer",
          "hotel-writer",
          "india-researcher",
          "juliet-verifier",
        ];
        await openBoardCard(title, async () => {
          const id = await wd.run<string>(
            `return document.querySelector("[data-realapp-fit]").getAttribute("data-board-card-id");`,
          );
          await seedRecipients(id, names);
        });
        await unfoldComment(form);
        await wd.until("the saved recipients adopted", async () => {
          const label = await wd.run<string>(
            `return document.querySelector(arguments[0] + ' [data-testid="composer-to-line"]')?.getAttribute("aria-label") ?? "";`,
            form,
          );
          return names.every((name) => label.includes(name)) ? true : null;
        });
        const ping = `Ping ${names.join(" ")} please.`;
        await wd.type(
          await wd.until("the comment box", () => wd.find(`${form} textarea`)),
          ping,
        );
        // Left and opened again, as a person comes back to a draft: the box
        // is first laid out holding it, never seen at one line.
        await returnToBoard();
        await openMadeCard();
        await wd.until("the draft kept", async () =>
          (await wd.run<string | null>(
            "return document.querySelector(arguments[0] + ' textarea')?.value ?? null;",
            form,
          )) === ping
            ? true
            : null,
        );
        await wd.click(await button("Send comment", form));
        await wd.until("the send error", () =>
          wd.find(`${form} [data-composer-alerts] [role="alert"]`),
        );
        // Fitted round the "To" row first: measured as it lands, the words
        // were still whole and the form twice its height.
        await settled(form);

        // The pinned area laid out with the switch, then without it, as the
        // box was before it had one. Offsets are from the area's content
        // top, so how far it is scrolled does not count.
        const fit = await wd.runAsync<{
          shown: Record<string, number>;
          gone: Record<string, number>;
          toSeen: number;
          toHeight: number;
          inLine: boolean;
          names: string[];
        }>(
          `const done = arguments[arguments.length - 1];
           const form = document.querySelector(arguments[0]);
           const area = form.closest("[data-card-dock]");
           const head = form.querySelector("[data-composer-head]");
           const to = form.querySelector("[data-composer-to]");
           const sw = head.querySelector("fieldset[data-markdown-view]");
           const at = (el) => el.getBoundingClientRect().top - area.getBoundingClientRect().top + area.scrollTop;
           const measure = () => ({
             head: head.getBoundingClientRect().height,
             to: at(to),
             form: form.getBoundingClientRect().height,
             content: area.scrollHeight,
           });
           const a = area.getBoundingClientRect();
           const t = to.getBoundingClientRect();
           const h = head.getBoundingClientRect();
           const inLine = sw !== null && [...sw.querySelectorAll("button")].every((b) => {
             const r = b.getBoundingClientRect();
             return r.top >= h.top && r.bottom <= h.bottom;
           });
           const names = sw === null ? [] : [...sw.querySelectorAll("button")].map((b) => b.getAttribute("aria-label") ?? (b.textContent ?? "").trim());
           const result = {
             shown: measure(),
             toSeen: Math.max(0, Math.min(t.bottom, a.bottom) - Math.max(t.top, a.top)),
             toHeight: t.height,
             inLine,
             names,
           };
           if (sw === null) { done({ ...result, gone: result.shown }); return; }
           sw.style.display = "none";
           requestAnimationFrame(() => requestAnimationFrame(() => {
             const gone = measure();
             sw.style.display = "";
             done({ ...result, gone });
           }));`,
          form,
        );
        await shot("compose-8-fit-420x280");
        expect(fit.names).toEqual(["Rendered", "Raw"]);
        expect(fit.inLine, "the switch sits inside the label's line").toBe(
          true,
        );
        expect(fit.shown, "the switch adds no height").toEqual(fit.gone);
        // The row wholly in sight, held as it was before the switch.
        expect(fit.toHeight).toBeGreaterThan(0);
        expect(fit.toSeen).toBe(fit.toHeight);
        expect(await axe(form)).toEqual([]);

        // With the refusal showing, the box is capped to what is left it
        // (`fitPinned`), and the preview takes that same cap. A draft the box
        // opened holding is capped as well: the box's least is one line,
        // whether or not it was ever seen at one.
        const capped = await pinnedSight(form);
        const boxCapped = await wd.run<boolean>(
          "const b = document.querySelector(arguments[0] + ' textarea'); return b.scrollHeight > b.clientHeight + 1;",
          form,
        );
        await pressByKeyboard(
          `${form} fieldset[data-markdown-view] button[aria-label="Rendered"]`,
        );
        await wd.until("the preview", () =>
          wd.find(`${form} section[aria-label^="Preview of"]`),
        );
        const cappedPreview = await pinnedSight(form);
        const previewFull = await wd.run<boolean>(
          "const p = document.querySelector(arguments[0] + ' section[aria-label^=\"Preview of\"]'); return p.scrollHeight > p.clientHeight + 1;",
          form,
        );
        await shot("compose-8b-fit-rendered-420x280");
        note("compose-8b-fit-rendered-420x280", {
          capped,
          boxCapped,
          cappedPreview,
          previewFull,
        });
        // Held to the room the refusal leaves it, short of its own most
        // lines and share of the window, and the preview to the same.
        expect(boxCapped, "the box is held to its cap").toBe(true);
        expect(capped.shown.height).toBeLessThan(
          await wd.run<number>("return Math.floor(window.innerHeight * 0.4);"),
        );
        expect(cappedPreview.shown.maxHeight).toBe(`${capped.shown.height}px`);
        expect(previewFull, "the preview has more than its cap").toBe(true);
        expect(cappedPreview.shown.height).toBe(capped.shown.height);
        // The words still come first, under the whole "To" row, and the area
        // is where it was.
        expect(capped.saidHeight).toBeGreaterThan(0);
        expect(cappedPreview.saidSeen).toBe(cappedPreview.saidHeight);
        expect(cappedPreview.toSeen).toBe(cappedPreview.toHeight);
        expect(cappedPreview.scrollTop).toBe(capped.scrollTop);
        // Fitted again as the window moves, the preview still standing in
        // the box's place: the refusal's cap holds.
        await wd.setSize(420, 286);
        const resized = await pinnedSight(form);
        note("compose-8c-fit-rendered-resized", resized);
        expect(resized.shown.kind).toBe("preview");
        expect(Number.parseFloat(resized.shown.maxHeight)).toBeLessThan(
          await wd.run<number>("return Math.floor(window.innerHeight * 0.4);"),
        );
        expect(resized.toSeen).toBe(resized.toHeight);
        expect(resized.saidSeen).toBe(resized.saidHeight);
      } finally {
        await leaveBox(form);
        await wd.setSize(was.width, was.height);
      }
    }, 120_000);

    // The same ruling while the person writes, and DL-641: who it goes to
    // whole, the line being typed and Send in sight as the box grows to its
    // most lines, and again on Rendered, which must leave the pinned area
    // where it was, never back at its top. The preview is no taller than the
    // box at its most: taller, it put Send under the area's foot. The switch,
    // off the label line the names take, stands whole beside Send, and a real
    // Tab reaches it from Send.
    it("at 420x280, typing and Rendered keep who it goes to, the typed line, Send and the switch in sight, the preview as tall as the box", async () => {
      const form = '[data-testid="kanban-comment-form"]';
      const was = await wd.size();
      try {
        await wd.setSize(420, 280);
        await openMadeCard();
        await leaveBox(form);
        const box = await wd.until("the comment box", () =>
          wd.find(`${form} textarea`),
        );
        await wd.click(box);
        const sw = `${form} fieldset[data-markdown-view]`;
        // Line by line, each as the editor inserts typed text: the driver's
        // own Return is a key event with no newline behind it. List items, so
        // the rendering keeps a line for each, as the box does.
        const typeLines = async (from: number, to: number) => {
          for (let i = from; i <= to; i += 1)
            await wd.run(
              "document.execCommand('insertText', false, arguments[0]); return true;",
              `${i === 1 ? "" : "\n"}- Line ${i} of it.`,
            );
        };
        const emptyBox = () =>
          wd.run(
            "document.execCommand('selectAll'); document.execCommand('delete'); return true;",
          );
        // The box as it was before the switch, which is main's: the switch
        // out of the layout, then the same lines typed.
        const without: Record<string, unknown> = {};
        await wd.run(
          "document.querySelector(arguments[0]).style.display = 'none'; return true;",
          sw,
        );
        await typeLines(1, 2);
        without.two = await pinnedSight(form);
        await typeLines(3, 9);
        without.nine = await pinnedSight(form);
        await shot("compose-9-typing-no-switch-420x280");
        await emptyBox();
        await wd.run(
          "document.querySelector(arguments[0]).style.display = ''; return true;",
          sw,
        );
        await wd.run(
          "document.querySelector(arguments[0] + ' textarea').focus(); return true;",
          form,
        );
        const withSwitch: Record<string, unknown> = {};
        await typeLines(1, 2);
        withSwitch.two = await pinnedSight(form);
        await typeLines(3, 9);
        const typing = await pinnedSight(form);
        withSwitch.nine = typing;
        await shot("compose-9-typing-420x280");
        note("compose-9-typing-420x280", { without, withSwitch });
        // The switch moves nothing while the box is typed in: what shows of
        // who it goes to and Send, and where the box and Send sit in the
        // area's content, are main's. Where the area rests is not compared:
        // WebKit's own caret reveal may leave it a few px from where the
        // composer would, with all of it still in sight.
        const sight = (s: unknown) => {
          const p = s as Awaited<ReturnType<typeof pinnedSight>> & {
            rects: { box: { top: number }; send: { top: number } };
          };
          return [
            p.toSeen,
            p.sendSeen,
            p.rects.box.top + p.scrollTop,
            p.rects.send.top + p.scrollTop,
          ];
        };
        expect(sight(withSwitch.two)).toEqual(sight(without.two));
        expect(sight(withSwitch.nine)).toEqual(sight(without.nine));
        // DL-641: the area cannot hold the "To" row, a line and Send, so the
        // row is folded into the label line, and at two lines and at nine who
        // it goes to, the line being typed and Send are all wholly in sight.
        for (const [lines, s] of Object.entries(withSwitch)) {
          const p = s as Awaited<ReturnType<typeof pinnedSight>>;
          const said = `${lines} lines: ${JSON.stringify(p)}`;
          expect(p.toWho, said).toBe("line");
          expect(p.toHeight, said).toBeGreaterThan(0);
          expect(p.toSeen, `who it goes to in sight, ${said}`).toBe(p.toHeight);
          expect(p.typedSeen, `the line being typed in sight, ${said}`).toBe(
            p.typedHeight,
          );
          expect(p.sendSeen, `Send in sight, ${said}`).toBe(p.sendHeight);
          // The switch, off the line the names now take, stands whole beside
          // Send: wrapped under it, it went past the area's foot.
          expect(p.switchOn, said).toBe("send");
          expect(p.switchHeight, said).toBeGreaterThan(0);
          expect(p.switchSeen, `the switch wholly in sight, ${said}`).toBe(
            p.switchHeight,
          );
        }
        // Send's words are short there, its name whole.
        expect(
          await wd.run<[string, string | null]>(
            `const b = document.querySelector(arguments[0] + ' [data-composer-send-row] button[type="submit"]');
             return [b.textContent.trim(), b.getAttribute("aria-label")];`,
            form,
          ),
        ).toEqual(["Send", "Send comment"]);
        // Grown to its most, so the preview of the same lines is too.
        expect(typing.shown.height).toBeLessThan(
          await wd.run<number>(
            "return document.querySelector(arguments[0] + ' textarea').scrollHeight;",
            form,
          ),
        );

        // Focus brings it into view, scrolling the area up to the label's
        // line; the press must not leave the area there.
        await pressByKeyboard(`${sw} button[aria-label="Rendered"]`);
        await wd.until("the preview", () =>
          wd.find(`${form} section[aria-label^="Preview of"]`),
        );
        const rendered = await pinnedSight(form);
        await shot("compose-10-rendered-420x280");
        note("compose-10-rendered-420x280", rendered);
        expect(rendered.shown.kind).toBe("preview");
        expect(rendered.shown.height, "the preview as tall as the box").toBe(
          typing.shown.height,
        );
        expect(
          rendered.scrollTop,
          "Rendered keeps the area at the foot, never its top",
        ).toBe(typing.scrollTop);
        expect(rendered.sendSeen, "Send in sight on Rendered").toBe(
          rendered.sendHeight,
        );
        expect(rendered.toSeen, "who it goes to in sight on Rendered").toBe(
          rendered.toHeight,
        );
        expect(rendered.switchSeen, "the switch in sight on Rendered").toBe(
          rendered.switchHeight,
        );
        expect(await axe(form)).toEqual([]);

        // The keyboard's way to it: real Tabs from Send pass the "+" and land
        // on the switch.
        await wd.run(
          "document.querySelector(arguments[0] + ' [data-composer-send-row] button[type=\"submit\"]').focus(); return true;",
          form,
        );
        const reached: string[] = [];
        for (let i = 0; i < 3; i += 1) {
          await tab();
          const at = await wd.run<string>(
            `const a = document.activeElement;
             return a.closest("fieldset[data-markdown-view]") ? "switch:" + a.getAttribute("aria-label") : (a.getAttribute("aria-label") ?? a.textContent.trim());`,
          );
          reached.push(at);
          if (at.startsWith("switch:")) break;
        }
        note("compose-10b-tab-to-switch", reached);
        expect(reached.at(-1), JSON.stringify(reached)).toMatch(
          /^switch:(Rendered|Raw)$/,
        );
      } finally {
        await leaveBox(form);
        await wd.setSize(was.width, was.height);
      }
    }, 120_000);

    // DL-641: folded into the label line while the box is typed in, the row
    // stays there only while the writing lasts. Grown to 800x600 meanwhile and
    // then left, with no resize after, the row must come back: it stuck.
    it("folded at 420x280 while typing, then grown to 800x600 and left, the To row comes back", async () => {
      const form = '[data-testid="kanban-comment-form"]';
      const was = await wd.size();
      try {
        await wd.setSize(420, 280);
        await openMadeCard();
        await leaveBox(form);
        await wd.click(
          await wd.until("the comment box", () => wd.find(`${form} textarea`)),
        );
        await wd.run(
          "document.execCommand('insertText', false, arguments[0]); return true;",
          "Typed while small.",
        );
        const small = await pinnedSight(form);
        expect(small.toWho, JSON.stringify(small)).toBe("line");
        await wd.setSize(800, 600);
        const grown = await pinnedSight(form);
        // Left, focus going out of the box and nothing resized after. Not a
        // press on the thread: that lands on whatever is under it there.
        await wd.run(
          "document.querySelector(arguments[0] + ' textarea').blur(); return true;",
          form,
        );
        await wd.until("focus out of the box", async () =>
          (await wd.run<boolean>(
            "return !document.querySelector(arguments[0]).contains(document.activeElement);",
            form,
          ))
            ? true
            : null,
        );
        const left = await pinnedSight(form);
        await shot("compose-13-left-at-800x600");
        note("compose-13-left-at-800x600", { small, grown, left });
        expect(left.toWho, JSON.stringify(left)).toBe("row");
        expect(left.toSeen).toBe(left.toHeight);
        expect(
          await wd.run<boolean>(
            "return document.querySelector(arguments[0]).hasAttribute('data-composer-line');",
            form,
          ),
        ).toBe(false);
      } finally {
        await leaveBox(form);
        await wd.setSize(was.width, was.height);
      }
    }, 120_000);

    // DL-641 item 2: folded into the label line, who it goes to keeps the
    // whole list, and the first name stays read however many there are and
    // however long. From the keyboard, as a person without a mouse reaches
    // it, names are taken off, and a different one added and taken off
    // again; the line's name says every name. Seen light and dark, for the
    // developer to read. The four names, a long one first, are the ones the
    // box keeps on the device for this card's comment, as a person's earlier
    // picks are: no window of the app adds a name to the board's own list,
    // which only a session connecting or the CLI's settings do.
    it("records the background-window harness limit: activeElement has no CSS focus or native key scrolling", async () => {
      await wd.run(`const control = document.createElement('div');
        control.id = 'realapp-scroll-control'; control.tabIndex = 0;
        control.setAttribute('role', 'group'); control.setAttribute('aria-label', 'Scroll control');
        control.style.cssText = 'position:fixed;top:80px;left:10px;width:160px;height:44px;overflow:auto;background:white;color:black;z-index:9999';
        const text = document.createElement('div'); text.style.height = '400px';
        text.textContent = 'Keyboard scrolling control'; control.append(text);
        document.body.append(control); return true;`);
      const observe = () =>
        wd.run<{
          active: boolean;
          top: number;
          focus: boolean;
          hasFocus: boolean;
        }>(`const c = document.getElementById('realapp-scroll-control');
        return { active: document.activeElement === c, top: c.scrollTop,
          focus: c.matches(':focus'), focusVisible: c.matches(':focus-visible'), hasFocus: document.hasFocus(),
          clientHeight: c.clientHeight, scrollHeight: c.scrollHeight,
          shadow: getComputedStyle(c).boxShadow, outline: getComputedStyle(c).outline };`);
      try {
        let at = await observe();
        for (let i = 0; i < 80 && !at.active; i += 1) {
          await tab();
          at = await observe();
        }
        note("native-scroll-control-before", at);
        expect(at.active).toBe(true);
        await wd.nativeInput(NATIVE_REPORT, {
          kind: "key",
          chars: "",
          key_code: 125,
          window: "main",
        });
        await new Promise((resolve) => setTimeout(resolve, 750));
        const after = await observe();
        note("native-scroll-control-after", after);
        await shot("native-scroll-control-focused");
        expect(after.active).toBe(true);
        expect(
          after.focus,
          "harness limit changed: reevaluate the native keyboard tier",
        ).toBe(false);
        expect(after.hasFocus).toBe(false);
        expect(after.top).toBe(at.top);
      } finally {
        await wd.run(
          "document.getElementById('realapp-scroll-control')?.remove(); return true;",
        );
      }
    });

    it("at 420x280, four long recipients scroll on their own while a typed line, Send and the switch stay visible", async () => {
      const form = '[data-testid="kanban-comment-form"]';
      const was = await wd.size();
      const board = await wd.invoke("hylla_kanban_board");
      if (!("ok" in board)) throw new Error(JSON.stringify(board));
      const card = (
        board.ok as {
          free_cards: { id: string; title: string }[];
        }
      ).free_cards.find((c) => c.title === `Made in the real app ${stamp}`);
      if (!card) throw new Error("the fixture card is missing");
      const names = [
        ...LONG_NAMES,
        "reviewer-with-a-long-name-for-the-recipient-region",
        "researcher-with-another-long-recipient-name",
      ];
      try {
        await seedRecipients(card.id, names);
        await wd.setSize(420, 280);
        await openMadeCard();
        await leaveBox(form);
        await wd.click(
          await wd.until("the comment box", () => wd.find(`${form} textarea`)),
        );
        await wd.run(
          "document.execCommand('insertText', false, arguments[0]); return true;",
          "A line that must stay visible.",
        );
        const sight = await pinnedSight(form);
        const recipients = await wd.run<{
          text: string;
          overflow: boolean;
          focusable: boolean;
          named: boolean;
          cue: boolean;
          wraps: boolean;
          sendHit: boolean;
          switchHit: boolean;
          editorHit: boolean;
        }>(
          `const form = document.querySelector(arguments[0]);
           const who = [...form.querySelectorAll('[data-composer-to], [data-testid="composer-to-line"]')]
             .find(e => e.getBoundingClientRect().height > 0);
           const summary = form.querySelector('[data-composer-to-summary]');
           const candidates = summary && summary.getBoundingClientRect().height > 0
             ? [summary, ...summary.querySelectorAll('*')]
             : who ? [who, ...who.querySelectorAll('*')] : [];
           const region = candidates.find(e => /auto|scroll/.test(getComputedStyle(e).overflowY) && e.scrollHeight > e.clientHeight);
           document.querySelectorAll('[data-realapp-recipient-scroll]').forEach(e => e.removeAttribute('data-realapp-recipient-scroll'));
           region?.setAttribute('data-realapp-recipient-scroll', '');
           const style = region && getComputedStyle(region);
           const hit = el => {
             if (!el) return false;
             const r = el.getBoundingClientRect();
             if (r.width <= 0 || r.height <= 0) return false;
             return [0.2, 0.5, 0.8].every(x => [0.2, 0.5, 0.8].every(y => {
               const target = document.elementFromPoint(r.left + r.width * x, r.top + r.height * y);
               return target !== null && (target === el || el.contains(target));
             }));
           };
           const switches = [...form.querySelectorAll('fieldset[data-markdown-view] button, fieldset[data-markdown-view] input')]
             .filter(e => e.getBoundingClientRect().height > 0);
           return {
             text: who?.textContent ?? '',
             overflow: !!region,
             focusable: !!region && region.tabIndex >= 0,
             named: !!region && !!(region.getAttribute('aria-label') || region.getAttribute('aria-labelledby')),
             cue: !!style && (style.overflowY === 'scroll' || style.scrollbarWidth !== 'none'),
             wraps: !!region && region.scrollWidth <= region.clientWidth + 1,
             sendHit: hit(form.querySelector('[data-composer-send-row] button[type="submit"]')),
             switchHit: switches.length > 0 && switches.every(hit),
             editorHit: hit(form.querySelector('textarea')),
           };`,
          form,
        );
        note("compose-four-long-recipients-joint-420x280", {
          sight,
          recipients,
        });
        await shot("compose-four-long-recipients-joint-420x280");
        const said = JSON.stringify({ sight, recipients });
        expect(sight.typedHeight, said).toBeGreaterThan(0);
        expect(sight.typedSeen, said).toBe(sight.typedHeight);
        expect(sight.sendHeight, said).toBeGreaterThan(0);
        expect(sight.sendSeen, said).toBe(sight.sendHeight);
        expect(sight.switchHeight, said).toBeGreaterThan(0);
        expect(sight.switchSeen, said).toBe(sight.switchHeight);
        for (const name of names) expect(recipients.text, said).toContain(name);
        expect(recipients.overflow, said).toBe(true);
        expect(recipients.focusable, said).toBe(true);
        expect(recipients.named, said).toBe(true);
        expect(recipients.cue, said).toBe(true);
        expect(recipients.wraps, said).toBe(true);
        expect(recipients.sendHit, said).toBe(true);
        expect(recipients.switchHit, said).toBe(true);
        expect(recipients.editorHit, said).toBe(true);

        const focusPath: string[] = [];
        let reached = false;
        for (let i = 0; i < 80 && !reached; i += 1) {
          await tab();
          const focus = await wd.run<{ region: boolean; label: string }>(
            `const a = document.activeElement;
             return {
               region: a === document.querySelector('[data-realapp-recipient-scroll]'),
               label: a?.getAttribute('aria-label') ?? a?.tagName ?? 'none',
             };`,
          );
          focusPath.push(focus.label);
          reached = focus.region;
        }
        note("compose-four-long-recipients-tab-path", focusPath);
        await shot("compose-four-long-recipients-focused-420x280");
        expect(reached, JSON.stringify(focusPath)).toBe(true);
        // Background native windows retain activeElement without CSS focus;
        // the focused WebKit tier owns keyboard scrolling and fragment traversal.
        const lineVisible =
          await wd.run<boolean>(`const region = document.querySelector('[data-realapp-recipient-scroll]');
          const r = region.getBoundingClientRect();
          const words = region.querySelector('[data-composer-to-words]');
          const range = document.createRange(); range.selectNodeContents(words);
          return [...range.getClientRects()].some(f => f.top >= r.top && f.bottom <= r.bottom);`);
        expect(lineVisible, "at least one whole painted line of names").toBe(
          true,
        );
      } finally {
        await wd.setSize(was.width, was.height);
      }
    });

    it("at 420x280, the label line's To keeps 4, 2 and 1 long names read and opens the whole list by keyboard: names taken off, a different one added and taken off, named in full, axe clean, light and dark", async () => {
      const form = '[data-testid="kanban-comment-form"]';
      const line = `${form} [data-testid="composer-to-line"]`;
      const was = await wd.size();
      const board = await wd.invoke("hylla_kanban_board");
      if (!("ok" in board)) throw new Error(JSON.stringify(board));
      const read = board.ok as {
        free_cards: { id: string; title: string }[];
        recipients_default?: string[];
      };
      const cardId = read.free_cards.find(
        (c) => c.title === `Made in the real app ${stamp}`,
      )?.id;
      if (cardId === undefined)
        throw new Error("the card the first test made is not on the board");
      const declared = read.recipients_default ?? [];
      // The theme the window had, put back after: a setting the window hears
      // as from another window, never saved.
      const stored = await wd.run<string | null>(
        "return window.localStorage.getItem('hylla-ui-theme-shadow');",
      );
      const theme = async (mode: string) => {
        const sent = await wd.invoke("plugin:event|emit", {
          event: "hylla://prefs-changed",
          payload: { key: "theme", value: mode },
        });
        if (!("ok" in sent)) throw new Error(`theme ${mode}: ${sent.err}`);
        if (mode === "system") return;
        await wd.until(`the ${mode} theme`, async () =>
          (await wd.run<boolean>(
            "return document.documentElement.classList.contains(arguments[0]);",
            mode,
          ))
            ? true
            : null,
        );
      };
      const picked = () =>
        wd.run<string[]>(
          "return JSON.parse(document.querySelector(arguments[0])?.getAttribute('data-recipients') ?? 'null');",
          line,
        );
      const focused = () =>
        wd.run<{ name: string; checked: string } | null>(
          `const a = document.activeElement;
             return a?.getAttribute("role") === "menuitemcheckbox"
               ? { name: a.textContent.trim(), checked: a.getAttribute("aria-checked") }
               : null;`,
        );
      const named = (names: readonly string[]) =>
        `To ${names.join(", ").replace(/, ([^,]*)$/, " and $1")}. Change who gets this`;
      const lineName = () =>
        wd.run<string | null>(
          "return document.querySelector(arguments[0]).getAttribute('aria-label');",
          line,
        );
      try {
        await wd.setSize(420, 280);
        // A long name first, then one the board offers, a long one and a
        // short one, as the box keeps a person's picks.
        const offered = declared.filter(
          (n) => !LONG_NAMES.includes(n) && n !== "reviewer",
        );
        const keep = [
          LONG_NAMES[0],
          offered[0] ?? "orchestrator",
          LONG_NAMES[1],
          "reviewer",
        ];
        await seedRecipients(cardId, keep);
        await openMadeCard();
        await leaveBox(form);
        await wd.click(
          await wd.until("the comment box", () => wd.find(`${form} textarea`)),
        );
        // Plainly the person's own words, never read as a label.
        await wd.run(
          "document.execCommand('insertText', false, arguments[0]); return true;",
          "Typed by the person.",
        );
        await wd.until("the To line in the label line", () => wd.find(line));
        const sight = await pinnedSight(form);
        expect(sight.toWho).toBe("line");
        // Full vertical traversal is checked by focused WebKit; this
        // background tier cannot see native scrolling through the inner clip.
        const all = await wd.until("four names on the line", async () => {
          const now = await picked();
          return now !== null && now.length === 4 ? now : null;
        });
        // The board's own name is shown by the name it goes by now, which
        // an alias may change.
        expect([all[0], ...all.slice(2)]).toEqual([keep[0], ...keep.slice(2)]);
        const four = await lineShows();
        note("compose-11-to-line-4-420x280", { all, four });
        expectWholeNamesSeen(four, all);
        for (const mode of ["light", "dark"]) {
          await theme(mode);
          await settled(form);
          await shot(`compose-11-to-line-4-420x280-${mode}`);
        }
        expect(await lineName()).toBe(named(all));

        // Reached by the keyboard from where the person is, the box being
        // typed in: real Tabs only (`tab`), on round the window to the
        // line. AppKit's carries no Shift, so it is the long way round.
        const path: string[] = [];
        const whereFocus = () =>
          wd.run<string>(
            `const a = document.activeElement;
               if (a === document.querySelector(arguments[0])) return "line";
               if (a === document.querySelector(arguments[1] + " textarea")) return "box";
               return a === null || a === document.body ? "body" : a.tagName + " " + (a.getAttribute("aria-label") ?? a.getAttribute("data-testid") ?? (a.textContent ?? "").trim().slice(0, 30));`,
            line,
            form,
          );
        expect(await whereFocus()).toBe("box");
        for (let i = 0; i < 80 && path.at(-1) !== "line"; i += 1) {
          await tab();
          path.push(await whereFocus());
        }
        note("compose-11-tab-from-box-to-line", path);
        expect(path.at(-1), JSON.stringify(path)).toBe("line");
        await wd.press(ENTER);
        await wd.until("the list, open", () =>
          wd.find('[role="menu"] [role="menuitemcheckbox"]'),
        );
        await menuSettled();
        expect(await axe('[role="menu"]'), "the open list").toEqual([]);
        for (const mode of ["light", "dark"]) {
          await theme(mode);
          await menuSettled();
          await shot(`compose-11-to-line-4-list-420x280-${mode}`);
        }
        // Down the list, Space taking off every name but the first. Each
        // stays listed, unticked, while the list is open, those the board
        // does not offer too, so the count holds.
        const listed = () =>
          wd.run<string[]>(
            `return [...document.querySelectorAll('[role="menu"] [role="menuitemcheckbox"]')].map((i) => i.textContent.trim());`,
          );
        const names = await listed();
        for (const name of all) expect(names).toContain(name);
        const items = names.length;
        for (let i = 0; i < items; i += 1) {
          const at = await wd.until("a name, focused", focused);
          if (at.checked === "true" && at.name !== all[0]) {
            const left = (await picked()).filter((n) => n !== at.name);
            await wd.press(SPACE);
            await wd.until(`${at.name} taken off`, async () =>
              JSON.stringify(await picked()) === JSON.stringify(left)
                ? true
                : null,
            );
          }
          if (i < items - 1) await wd.press(ARROW_DOWN);
        }
        const before = await picked();
        expect(before).toEqual([all[0]]);
        expect(await listed()).toEqual(names);
        expect(await lineName()).toBe(named(before));
        await menuSettled();
        const one = await lineShows();
        note("compose-11-to-line-1-420x280", { before, one });
        expectWholeNamesSeen(one, before);
        for (const mode of ["light", "dark"]) {
          await theme(mode);
          await menuSettled();
          await shot(`compose-11-to-line-1-list-420x280-${mode}`);
        }
        // Up the list past the name just taken off, to another not picked:
        // Space picks it, a second name beside the first; Space again takes
        // it off. Arrows only: the driver sends Home as a letter, which the
        // list takes as typing to find a name, and swallows the Space after.
        await wd.press(ARROW_UP);
        for (let step = 0; ; step += 1) {
          const at = await wd.until("a name, focused", focused);
          if (at.checked === "false") break;
          if (step > 20) throw new Error("no name in the list is unpicked");
          await wd.press(ARROW_UP);
        }
        const first = await wd.until("an unpicked name, focused", focused);
        expect(first.checked).toBe("false");
        expect(before).not.toContain(first.name);
        const toggled = [...before, first.name];
        await wd.press(SPACE);
        await wd.until(`${first.name} picked`, async () =>
          JSON.stringify(await picked()) === JSON.stringify(toggled)
            ? true
            : null,
        );
        // The line says the change, and every name.
        expect(await lineName()).toBe(named(toggled));
        // Two names: the first still read on the line, the rest counted.
        await menuSettled();
        const two = await lineShows();
        note("compose-12-to-line-2-420x280", { toggled, two });
        expectWholeNamesSeen(two, toggled);
        for (const mode of ["light", "dark"]) {
          await theme(mode);
          await menuSettled();
          await shot(`compose-12-to-line-2-list-420x280-${mode}`);
        }
        expect(await axe('[role="menu"]'), "the open list").toEqual([]);
        expect(await axe(form)).toEqual([]);
        await wd.press(SPACE);
        await wd.until(`${first.name} taken off again`, async () =>
          JSON.stringify(await picked()) === JSON.stringify(before)
            ? true
            : null,
        );
        // Escape closes the list and gives focus back to the line.
        await wd.press(ESCAPE);
        await wd.until("the list closed, focus on the line", async () =>
          (await wd.run<boolean>(
            "return document.querySelector('[role=\"menu\"]') === null && document.activeElement === document.querySelector(arguments[0]);",
            line,
          ))
            ? true
            : null,
        );
        await settled(form);
        for (const mode of ["light", "dark"]) {
          await theme(mode);
          await settled(form);
          await shot(`compose-12-to-line-1-420x280-${mode}`);
        }
        expect(await axe(form)).toEqual([]);
      } finally {
        await theme(stored ?? "system");
        await leaveBox(form);
        await wd.setSize(was.width, was.height);
      }
    }, 120_000);
  },
);
