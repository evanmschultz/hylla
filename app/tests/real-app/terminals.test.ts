import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { OPEN_PALETTE, WebDriver } from "./webdriver";

/**
 * THE TERMINAL SESSIONS ON THE REAL DESKTOP APP (DL-429, DL-462, DL-435): the
 * Settings list of every terminal the app's terminal service runs, naming one
 * there with Enter, a name past the declared limit refused by name, an
 * invisible format character refused by its code point, Cancel taking the
 * refusal away, a long
 * name cut on one line with every button still in reach, resetting one,
 * closing one and its tab, and "Reset terminal" from the command palette.
 * Everything runs on the app's own windows and its own terminal service.
 *
 * A reset is seen where a person sees it: xterm marks a terminal whose
 * program asked for the mouse with `enable-mouse-events`, which is what turns
 * a scroll into text typed at the prompt; the reset takes it off.
 *
 * Opt-in, as every test that opens a window is: it needs a desktop built with
 * the `wdio` feature, running in the background. Without that it reports
 * SKIP. The gate runs this file through `src-tauri/tests/real_app_terminals.rs`,
 * on an app of its own: it takes that app's focus and windows.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

/** WebDriver's Enter key. */
const ENTER = "";
/** AppKit's virtual key for Return. */
const KVK_RETURN = 36;
/** Where the app writes AppKit's report on a native key. */
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-terminals-native-${process.pid}.json`,
);
/** The shipped `terminal.sessions` `name_max_chars`. */
const NAME_MAX = 120;

type Session = {
  id: number;
  name: string | null;
  ended: number | null;
  outputMs: number | null;
};

describe.skipIf(WEBDRIVER === undefined)(
  "terminal sessions on the real desktop app",
  () => {
    let wd: WebDriver;
    let main: string;
    const made: number[] = [];

    async function shot(name: string): Promise<void> {
      if (!SHOTS) return;
      mkdirSync(SHOTS, { recursive: true });
      writeFileSync(
        path.join(SHOTS, `terminals-${name}.png`),
        await wd.screenshot(),
      );
    }

    async function ok(cmd: string, args: Record<string, unknown> = {}) {
      const said = await wd.invoke(cmd, args);
      if (!("ok" in said))
        throw new Error(`${cmd}: ${JSON.stringify(said.err)}`);
      return said.ok;
    }

    const sessions = async () => (await ok("pty_sessions")) as Session[];

    /** Runs `command` from the main window's command palette. */
    async function palette(command: string): Promise<void> {
      await wd.switchTo(main);
      const PALETTE = OPEN_PALETTE;
      // What the window and the palette do meanwhile is recorded, so a
      // command that never shows can be told apart from a covered window
      // or a palette closing under the typing.
      await wd.run(
        `const log = (window.__pal = []);
         const t0 = performance.now();
         const at = () => Math.round(performance.now() - t0);
         const box = () => document.querySelector(arguments[0]) !== null;
         window.addEventListener('blur', () => log.push(at() + ' window blur'));
         window.addEventListener('focus', () => log.push(at() + ' window focus'));
         document.addEventListener('visibilitychange', () => log.push(at() + ' visibility ' + document.visibilityState));
         document.addEventListener('pointerdown', (e) => log.push(at() + ' pointerdown ' + e.target.tagName), true);
         log.push(at() + ' start visibility ' + document.visibilityState);
         document.addEventListener('focusin', (e) => log.push(at() + ' focusin ' + (e.target.tagName + '.' + (e.target.className||'').toString().slice(0,40))), true);
         document.addEventListener('keydown', (e) => log.push(at() + ' keydown ' + e.key), true);
         let was = box();
         new MutationObserver(() => { const now = box(); if (now !== was) { log.push(at() + ' palette ' + (now ? 'open' : 'closed') + ' hasFocus=' + document.hasFocus()); was = now; } })
           .observe(document.body, { childList: true, subtree: true });
         return true;`,
        PALETTE,
      );
      if ((await wd.find(PALETTE)) === null)
        await wd.click(
          await wd.until("the palette button", async () =>
            (await wd.run<boolean>(
              `const b = [...document.querySelectorAll("button")].find((b) =>
                 (b.getAttribute("aria-label") || b.title || b.textContent.trim()) === "Command palette");
               b?.setAttribute("data-realapp-palette", "");
               return b !== undefined;`,
            ))
              ? wd.find("[data-realapp-palette]")
              : null,
          ),
        );
      const box = await wd.until("the palette", () => wd.find(PALETTE));
      await wd.clear(box);
      await wd.type(box, command);
      await wd.until(`"${command}" in the palette`, async () => {
        const seen = await wd.run<{
          value: string | null;
          focused: boolean;
          options: string[];
        }>(
          `const box = document.querySelector(arguments[0]);
           return {
             value: box?.value ?? null,
             focused: box !== null && document.activeElement === box,
             options: [...document.querySelectorAll('[role="option"]')]
               .map((o) => (o.textContent ?? "").trim()),
           };`,
          PALETTE,
        );
        if (seen.options.some((o) => o.includes(command))) return true;
        const pal = await wd.run<string[]>("return window.__pal ?? [];");
        throw new Error(
          `the palette holds ${JSON.stringify(seen.value)} (focused: ${seen.focused}) and offers ${JSON.stringify(seen.options.slice(0, 6))}; events ${JSON.stringify(pal)}`,
        );
      });
      await wd.press(ENTER);
    }

    /**
     * A new terminal from the palette: its number, once its shell runs AND the
     * main window shows it. The service lists the shell before the window has
     * switched to its tab; typed into then, a line lands in whichever terminal
     * was showing, which under load is a step that never sees it.
     */
    async function newTerminal(): Promise<number> {
      const before = new Set((await sessions()).map((s) => s.id));
      await palette("New terminal");
      const id = await wd.until("the new terminal's shell", async () => {
        const fresh = (await sessions()).find((s) => !before.has(s.id));
        return fresh === undefined ? null : fresh.id;
      });
      made.push(id);
      await showing(id);
      return id;
    }

    /** Waits until the main window's active tab is terminal `id`'s. */
    async function showing(id: number): Promise<void> {
      await wd.switchTo(main);
      await wd.until(`terminal ${id}'s tab showing`, async () => {
        const active = await wd.run<string | null>(
          `return document.querySelector('[data-tab-activation][aria-pressed="true"]')?.getAttribute('title') ?? null;`,
        );
        if (active?.endsWith(` ${id}`)) return true;
        throw new Error(`the tab showing is ${JSON.stringify(active)}`);
      });
    }

    /** Types `line` and Enter into the terminal the main window shows. */
    async function typeLine(line: string): Promise<void> {
      await wd.switchTo(main);
      const typed = await wd.run<boolean>(
        `const ta = [...document.querySelectorAll('.xterm-helper-textarea')]
           .find((t) => t.closest('.xterm')?.offsetParent !== null);
         if (!ta) return false;
         ta.focus();
         ta.dispatchEvent(new InputEvent('input',
           { data: arguments[0], inputType: 'insertText', bubbles: true, cancelable: true }));
         for (const type of ['keydown', 'keyup'])
           ta.dispatchEvent(new KeyboardEvent(type,
             { key: 'Enter', code: 'Enter', keyCode: 13, bubbles: true, cancelable: true }));
         return true;`,
        line,
      );
      expect(typed, "a terminal is showing").toBe(true);
    }

    /** Whether the terminal the main window shows has the mouse on. */
    async function mouseOn(): Promise<boolean | null> {
      await wd.switchTo(main);
      return wd.run<boolean | null>(
        `const x = [...document.querySelectorAll('.xterm')]
           .find((t) => t.offsetParent !== null);
         return x ? x.classList.contains('enable-mouse-events') : null;`,
      );
    }

    async function waitMouse(on: boolean, what: string): Promise<void> {
      await wd.until(what, async () =>
        (await mouseOn()) === on ? true : null,
      );
    }

    /** Ctrl+C into the terminal the main window shows. */
    async function interrupt(): Promise<void> {
      await wd.switchTo(main);
      await wd.run(
        `const ta = [...document.querySelectorAll('.xterm-helper-textarea')]
           .find((t) => t.closest('.xterm')?.offsetParent !== null);
         ta?.focus();
         for (const type of ['keydown', 'keyup'])
           ta?.dispatchEvent(new KeyboardEvent(type,
             { key: 'c', code: 'KeyC', keyCode: 67, ctrlKey: true, bubbles: true, cancelable: true }));`,
      );
    }

    /**
     * Waits until a press at `row`'s start would land on the shown grid, as
     * the page itself hit-tests it. A grid just given to a terminal stays
     * hidden until the page draws a frame, and a palette that just closed
     * stays over the page until its fade ends; a window other windows cover
     * does neither until it shows, and AppKit's press would land on whatever
     * is there.
     */
    async function landsOnGrid(row: {
      left: number;
      y: number;
    }): Promise<void> {
      await wd.until("a press on the shown grid", async () => {
        const at = await wd.run<{ on: boolean; hit: string; page: string }>(
          `const x = [...document.querySelectorAll('.xterm')]
             .find((t) => t.offsetParent !== null);
           const screen = x?.querySelector('.xterm-screen');
           const hit = document.elementFromPoint(arguments[0].left, arguments[0].y);
           return {
             on: !!screen && !!hit && screen.contains(hit),
             hit: hit ? hit.tagName + '.' + String(hit.className).slice(0, 40) : 'nothing',
             page: document.visibilityState,
           };`,
          row,
        );
        if (at.on) return true;
        throw new Error(
          `a press there lands on ${at.hit}; the page is ${at.page}`,
        );
      });
    }

    /**
     * A program in the terminal shown asks for the mouse and keeps running:
     * the shell's own prompt turns the mouse off again, so only a reset can
     * while the program runs. Ctrl+C first ends one an earlier step left.
     */
    async function leaveMouseOn(): Promise<void> {
      await interrupt();
      await typeLine("printf '\\033[?1000h\\033[?1006h'; sleep 600");
      await waitMouse(true, "the program's mouse on in the terminal");
    }

    /**
     * The Settings window, open on the terminal list and read afresh with its
     * own Refresh: the window may have read the list before these terminals
     * started. Not a reload: a WebDriver call sent while the page navigates
     * can go unanswered until the request times out.
     */
    async function settings(): Promise<string> {
      await ok("open_settings_window", { tab: "terminals" });
      const handle = await wd.windowShowing(/settings\.html$/);
      await wd.click(
        await wd.until("the terminal list's Refresh", async () =>
          (await wd.run<boolean>(
            `const b = [...document.querySelectorAll('[data-testid="terminal-sessions"] button')]
               .find((b) => b.textContent.trim() === 'Refresh' && !b.disabled);
             b?.setAttribute('data-realapp-refresh', '');
             return b !== undefined;`,
          ))
            ? wd.find("[data-realapp-refresh]")
            : null,
        ),
      );
      return handle;
    }

    const row = (id: number) =>
      `[data-testid="terminal-session-row"][data-session="${id}"]`;

    /** The button `label` in terminal `id`'s Settings row. */
    async function rowButton(id: number, label: RegExp): Promise<string> {
      return wd.until(`${label} on terminal ${id}`, async () =>
        (await wd.run<boolean>(
          `const b = [...document.querySelectorAll(arguments[0] + ' button')]
             .find((b) => new RegExp(arguments[1]).test(b.getAttribute('aria-label') ?? ''));
           document.querySelectorAll('[data-realapp-button]')
             .forEach((e) => e.removeAttribute('data-realapp-button'));
           b?.setAttribute('data-realapp-button', '');
           return b !== undefined && !b.disabled;`,
          row(id),
          label.source,
        ))
          ? wd.find("[data-realapp-button]")
          : null,
      );
    }

    /**
     * Opens the rename box on `id`'s row in Settings, types `name`, and
     * presses Return through AppKit: WebDriver's own key is a page event, and
     * a page event never runs the browser's default action, which is all
     * Enter in a form's text box relies on.
     */
    async function renameByEnter(
      settingsWindow: string,
      id: number,
      name: string,
    ): Promise<void> {
      await wd.switchTo(settingsWindow);
      await wd.click(await rowButton(id, /^Rename /));
      const box = await wd.until("the rename box", () =>
        wd.find(`${row(id)} input`),
      );
      await wd.clear(box);
      await wd.type(box, name);
      await wd.switchTo(main);
      await wd.nativeInput(NATIVE_REPORT, {
        kind: "key",
        chars: "\r",
        key_code: KVK_RETURN,
        window: "settings",
      });
      await wd.switchTo(settingsWindow);
    }

    /** Cancels the rename open on `id`'s row; the refusal goes with it. */
    async function cancelRename(id: number): Promise<void> {
      await wd.click(
        await wd.until("Cancel", async () =>
          (await wd.run<boolean>(
            `const b = [...document.querySelectorAll(arguments[0] + ' button')]
               .find((b) => b.textContent.trim() === 'Cancel');
             document.querySelectorAll('[data-realapp-cancel]')
               .forEach((e) => e.removeAttribute('data-realapp-cancel'));
             b?.setAttribute('data-realapp-cancel', '');
             return b !== undefined;`,
            row(id),
          ))
            ? wd.find("[data-realapp-cancel]")
            : null,
        ),
      );
      await wd.until("the refusal gone on Cancel", async () =>
        (await alerts()).length === 0 ? true : null,
      );
    }

    const rowName = (id: number) =>
      wd.run<string | null>(
        `return document.querySelector(arguments[0] + ' [data-testid="terminal-session-name"]')?.textContent ?? null;`,
        row(id),
      );

    /**
     * Whether anything in the terminal list, or the box it scrolls in, is
     * wider than its room: what makes the page scroll sideways.
     */
    const sideways = () =>
      wd.run<boolean>(
        `const wide = (e) => e.scrollWidth > e.clientWidth + 1;
         let at = document.querySelector('[data-testid="terminal-sessions"]');
         while (at) {
           if (wide(at)) return true;
           at = at.parentElement;
         }
         return [...document.querySelectorAll('[role="alertdialog"], [role="alertdialog"] *')].some(wide);`,
      );

    const alerts = () =>
      wd.run<string[]>(
        `return [...document.querySelectorAll('[role="alert"]')].map((a) => a.textContent ?? "");`,
      );

    beforeAll(async () => {
      wd = await WebDriver.open(WEBDRIVER as string);
      await wd.until("the IPC bridge in the page", async () =>
        (await wd.run<boolean>(
          "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
        ))
          ? true
          : null,
      );
      main = await wd.windowShowing(/^\/(index\.html)?$/);
    }, 60_000);

    afterAll(async () => {
      for (const id of made) {
        // Already ended by the test is fine; the rest are ended here.
        await wd?.invoke("pty_end", { id }).catch(() => {});
      }
      await wd?.close();
    });

    // A window is listed from the moment it is built, while its page is still
    // the blank one it starts on. Its page is read over and over, as finding
    // it does, straight through the change to Settings: no read may be lost.
    it("reads a Settings window's page from the moment it opens", async () => {
      // A read is milliseconds; one lost to the page changing under it waits
      // out the driver's whole 30 s script timeout.
      const READ_MS = 10_000;
      for (let round = 0; round < 10; round++) {
        if ((await wd.windowHandles()).includes("settings")) {
          await wd.switchTo("settings");
          await wd.closeWindow();
        }
        await wd.switchTo(main);
        await ok("open_settings_window", { tab: "terminals" });
        const seen: string[] = [];
        for (;;) {
          const started = Date.now();
          const page = await wd
            .pagePath("settings")
            .catch((e: unknown) => `refused: ${String(e)}`);
          const took = Date.now() - started;
          seen.push(`${page} ${took} ms`);
          expect(took, `round ${round}, reads ${seen.join(", ")}`).toBeLessThan(
            READ_MS,
          );
          if (page.endsWith("settings.html")) break;
          expect(seen.length, `round ${round}: never Settings`).toBeLessThan(
            400,
          );
        }
      }
    }, 240_000);

    it("lists, names, resets and closes terminals, and the palette resets one", async () => {
      const first = await newTerminal();
      const second = await newTerminal();
      // The second shows now; a program in it leaves the mouse on.
      await leaveMouseOn();

      // Every row the service gives has the fields the front end reads, and
      // the app's tests answer `pty_sessions` with (`TerminalSession` in
      // `terminalNames.ts`), and no others.
      for (const s of await sessions()) {
        expect(Object.keys(s).sort()).toEqual([
          "command",
          "computer",
          "ended",
          "folder",
          "id",
          "name",
          "outputMs",
          "service",
          "shellPid",
          "startedMs",
        ]);
      }

      const settingsWindow = await settings();
      for (const id of [first, second]) {
        await wd.until(`terminal ${id} listed`, () => wd.find(row(id)));
      }
      await shot("listed");

      // Named with Enter, as a person names it.
      await renameByEnter(settingsWindow, first, "REAL APP MAIN");
      await wd.until("the new name on the row", async () =>
        (await rowName(first)) === "REAL APP MAIN" ? true : null,
      );
      expect((await sessions()).find((s) => s.id === first)?.name).toBe(
        "REAL APP MAIN",
      );

      // One past the declared limit is refused, naming it; the name stays.
      await renameByEnter(settingsWindow, first, "y".repeat(NAME_MAX + 1));
      const refused = await wd.until("the refusal", async () => {
        const said = await alerts();
        return said.some((a) => a.includes(`at most ${NAME_MAX} characters`))
          ? said
          : null;
      });
      expect(refused.join("\n")).toContain("name_max_chars");
      await shot("too-long-refused");
      await cancelRename(first);

      // An invisible character that turns the text around is refused by its
      // code point: the name shown would not be the name kept.
      await renameByEnter(settingsWindow, first, "‮evil tab");
      await wd.until("the format character refused", async () =>
        (await alerts()).some((a) => a.includes("U+202E")) ? true : null,
      );
      await shot("format-character-refused");
      await cancelRename(first);
      expect((await sessions()).find((s) => s.id === first)?.name).toBe(
        "REAL APP MAIN",
      );

      // A name at the limit: one line, cut with an ellipsis, every button
      // inside the window.
      const longest = `LONG ${"z".repeat(NAME_MAX - 5)}`;
      await renameByEnter(settingsWindow, second, longest);
      await wd.until("the longest name on the row", async () =>
        (await rowName(second)) === longest ? true : null,
      );
      const fit = await wd.run<{
        lines: number;
        cut: boolean;
        title: string | null;
        buttons: boolean[];
      }>(
        `const name = document.querySelector(arguments[0] + ' [data-testid="terminal-session-name"]');
         const style = getComputedStyle(name);
         const width = document.documentElement.clientWidth;
         return {
           lines: Math.round(name.getBoundingClientRect().height / parseFloat(style.lineHeight)),
           cut: name.scrollWidth > name.clientWidth && style.textOverflow === 'ellipsis',
           title: name.getAttribute('title'),
           buttons: [...document.querySelectorAll(arguments[0] + ' button')].map((b) => {
             const r = b.getBoundingClientRect();
             return r.width > 0 && r.left >= 0 && r.right <= width;
           }),
         };`,
        row(second),
      );
      await shot("longest-name");
      expect(fit).toEqual({
        lines: 1,
        cut: true,
        title: longest,
        buttons: [true, true, true],
      });

      // The tab shows the name, cut, and whole on hover.
      await wd.switchTo(main);
      const tab = await wd.until(
        "the named tab",
        async () =>
          (await wd.run<{ cut: boolean; text: string } | null>(
            `const b = [...document.querySelectorAll('[data-tab-activation]')]
             .find((b) => b.getAttribute('title') === arguments[0]);
           if (!b) return null;
           const label = b.querySelector('.truncate');
           return { cut: label.scrollWidth > label.clientWidth, text: label.textContent };`,
            longest,
          )) ?? null,
      );
      expect(tab).toEqual({ cut: true, text: longest });
      await shot("longest-tab");

      // Reset from Settings: the terminal shown loses the program's mouse.
      await wd.switchTo(settingsWindow);
      await wd.click(await rowButton(second, /^Reset /));
      await wd.until("Settings says it reset", async () =>
        (await wd.run<boolean>(
          `return [...document.querySelectorAll('[role="status"]')]
             .some((s) => (s.textContent ?? "").startsWith('Reset '));`,
        ))
          ? true
          : null,
      );
      await waitMouse(false, "the mouse off after Settings reset it");
      // What Settings says names the terminal whole, and wraps it: the page
      // never scrolls sideways.
      await wd.switchTo(settingsWindow);
      expect(await sideways()).toBe(false);
      await shot("settings-reset");

      // Reset from the palette, the same.
      await leaveMouseOn();
      await palette("Reset terminal");
      await waitMouse(false, "the mouse off after the palette reset it");
      await shot("palette-reset");

      // The one showing, with its program still running, closed from
      // Settings after a confirm that says what happens to it: a close goes
      // everywhere (DL-685 item 2).
      const tabsBefore = await wd.run<number>(
        "return document.querySelectorAll('[data-tab-activation]').length;",
      );
      await wd.switchTo(settingsWindow);
      await wd.click(await rowButton(second, /^Close /));
      const dialog = await wd.until(
        "the confirm",
        async () =>
          (await wd.run<string | null>(
            `return document.querySelector('[role="alertdialog"]')?.textContent ?? null;`,
          )) ?? null,
      );
      expect(dialog).toContain(`Close “${longest}”?`);
      expect(dialog).toContain(
        "Its shell ends, and so does everything running in it. Unsaved work in it is lost. It closes on every device.",
      );
      // Where it ends up, then: the whole of it inside the window. Its
      // entrance is ended here rather than waited on: a window another app
      // covers stops animating, so a full tier left it part way for good. The
      // layout read below is the one the entrance ends at either way.
      await wd.until("the confirm settled", async () =>
        (await wd.run<boolean>(
          `const d = document.querySelector('[role="alertdialog"]');
           if (d === null) return false;
           for (const a of d.getAnimations({ subtree: true })) a.finish();
           return getComputedStyle(d).opacity === '1';`,
        ))
          ? true
          : null,
      );
      expect(
        await wd.run<boolean>(
          `const r = document.querySelector('[role="alertdialog"]').getBoundingClientRect();
           return r.left >= 0 && r.right <= document.documentElement.clientWidth;`,
        ),
      ).toBe(true);
      expect(await sideways()).toBe(false);
      await shot("close-confirm");
      await wd.click(
        await wd.until("Close terminal", async () =>
          (await wd.run<boolean>(
            `const b = [...document.querySelectorAll('[role="alertdialog"] button')]
               .find((b) => b.textContent.trim() === 'Close terminal');
             b?.setAttribute('data-realapp-confirm', '');
             return b !== undefined;`,
          ))
            ? wd.find("[data-realapp-confirm]")
            : null,
        ),
      );
      await wd.until("the row gone", async () =>
        (await wd.find(row(second))) === null ? true : null,
      );
      await wd.until("the terminal gone from the service", async () =>
        (await sessions()).some((s) => s.id === second) ? null : true,
      );
      await wd.switchTo(main);
      await wd.until("its tab closed", async () =>
        (await wd.run<number>(
          "return document.querySelectorAll('[data-tab-activation]').length;",
        )) ===
        tabsBefore - 1
          ? true
          : null,
      );
      const titles = await wd.run<(string | null)[]>(
        `return [...document.querySelectorAll('[data-tab-activation]')]
           .map((b) => b.getAttribute('title'));`,
      );
      expect(titles).not.toContain(longest);
      expect(titles).toContain("REAL APP MAIN");
      await wd.switchTo(settingsWindow);
      expect(await alerts()).toEqual([]);
      await shot("closed");
    }, 240_000);

    // The Terminal tab opens on its fonts: the palette's "Terminal sessions"
    // must land on the sessions, in sight, with the keyboard there.
    it("the palette's Terminal sessions lands on the sessions part", async () => {
      // From the top of another tab, so landing is the palette's doing.
      await ok("open_settings_window", { tab: "general" });
      const settingsWindow = await wd.windowShowing(/settings\.html$/);
      await wd.until("General drawn", () =>
        wd.find('[data-testid="global-fonts"]'),
      );
      await palette("Terminal sessions");
      await wd.switchTo(settingsWindow);
      const landed = await wd.until("the sessions in sight", async () => {
        const at = await wd.run<{
          tab: string | null;
          top: number;
          bottom: number;
          viewTop: number;
          viewBottom: number;
          focused: boolean;
        } | null>(
          `const part = document.querySelector('[data-setting-title="Terminal sessions"]');
           const main = document.querySelector("main");
           if (!part || !main) return null;
           const r = part.getBoundingClientRect();
           const v = main.getBoundingClientRect();
           return {
             tab: document.querySelector('[role="tab"][aria-selected="true"]')?.textContent?.trim() ?? null,
             top: r.top, bottom: r.bottom, viewTop: v.top, viewBottom: v.bottom,
             focused: part.contains(document.activeElement),
           };`,
        );
        // Smooth scrolling ends in sight; until then, ask again.
        return at !== null && at.top >= at.viewTop && at.bottom <= at.viewBottom
          ? at
          : null;
      });
      await shot("palette-sessions");
      expect({ tab: landed.tab, focused: landed.focused }).toEqual({
        tab: "Terminal",
        focused: true,
      });
    }, 60_000);

    // A window covered by others stops animating, so a palette that just ran
    // a command stays in the page, fading out, until the window shows again,
    // then goes. The next command must open a palette of its own, not type
    // into that one. Here the fade is held for a minute, as a covered window
    // holds it.
    it("a command run while the last palette still fades out", async () => {
      await wd.switchTo(main);
      await wd.run(
        `const s = document.createElement('style');
         s.id = 'realapp-held-fade';
         s.textContent = '@keyframes realapp-held-palette-exit { from { opacity: 1; } to { opacity: 0; } } [role="dialog"][data-state="closed"] { animation: realapp-held-palette-exit 60s linear both !important; }';
         document.head.append(s);`,
      );
      try {
        await palette("Terminal sessions");
        const fading = await wd.run<{
          closedDialog: boolean;
          input: boolean;
          animationName: string | null;
          animationDuration: string | null;
        }>(
          `const dialog = document.querySelector('[role="dialog"][data-state="closed"]');
           const style = dialog ? getComputedStyle(dialog) : null;
           return {
             closedDialog: dialog !== null,
             input: Boolean(dialog?.querySelector('input[placeholder^="Type a command"]')),
             animationName: style?.animationName ?? null,
             animationDuration: style?.animationDuration ?? null,
           };`,
        );
        console.log("held closed palette", JSON.stringify(fading));
        expect(fading, "the last palette is still fading out").toEqual({
          closedDialog: true,
          input: true,
          animationName: "realapp-held-palette-exit",
          animationDuration: "60s",
        });
        await palette("Terminal sessions");
      } finally {
        await wd.run("document.getElementById('realapp-held-fade')?.remove();");
      }
    }, 90_000);

    /**
     * What the Edit menu's Copy leaves on the app's private pasteboard, after
     * `before` was put there: Copy goes through AppKit's menu to WebKit, which
     * asks the focused terminal for its selection.
     */
    async function menuCopy(before: string): Promise<string | null> {
      await wd.nativeInput(NATIVE_REPORT, { kind: "put_text", text: before });
      await wd.nativeInput(NATIVE_REPORT, { kind: "menu_item", chars: "c" });
      const board = await wd.nativeInput(NATIVE_REPORT, {
        kind: "read_pasteboard",
      });
      expect(board.private, "the copy went to the private pasteboard").toBe(
        true,
      );
      return (board.text as string | null) ?? null;
    }

    /** The shown terminal's first row, end to end, in page px. */
    const firstRow = () =>
      wd.run<{ left: number; right: number; y: number; dpr: number } | null>(
        `const x = [...document.querySelectorAll('.xterm')]
           .find((t) => t.offsetParent !== null);
         const r = x?.querySelector('.xterm-screen')?.getBoundingClientRect();
         return r ? { left: r.left + 1, right: r.right - 1, y: r.top + 4,
                      dpr: window.devicePixelRatio } : null;`,
      );

    /**
     * A drag along the first row with Option held, as page events: AppKit's
     * mouse here takes no modifier, and xterm reads Option off the event
     * whichever way it came.
     */
    const optionDrag = (row: { left: number; right: number; y: number }) =>
      wd.run(
        `const x = [...document.querySelectorAll('.xterm')]
           .find((t) => t.offsetParent !== null);
         const screen = x.querySelector('.xterm-screen');
         const at = (clientX) => ({ clientX, clientY: arguments[0].y,
           altKey: true, bubbles: true, cancelable: true });
         screen.dispatchEvent(new MouseEvent('mousedown',
           { ...at(arguments[0].left), button: 0, buttons: 1, detail: 1 }));
         document.dispatchEvent(new MouseEvent('mousemove',
           { ...at(arguments[0].right), buttons: 1 }));
         document.dispatchEvent(new MouseEvent('mouseup',
           { ...at(arguments[0].right), button: 0 }));`,
        row,
      );

    it("selects under a program that holds the mouse, copies, and keeps it through output", async () => {
      const id = await newTerminal();
      const lastOutput = async () =>
        (await sessions()).find((s) => s.id === id)?.outputMs ?? 0;
      /** A primary-button drag along `row` by AppKit's own mouse. */
      const appKitDrag = async (row: {
        left: number;
        right: number;
        y: number;
        dpr: number;
      }) => {
        for (const [phase, x] of [
          ["down", row.left],
          ["drag", row.right],
          ["up", row.right],
        ] as const) {
          await wd.nativeInput(NATIVE_REPORT, {
            kind: "left_mouse",
            phase,
            x,
            y: row.y,
            device_pixel_ratio: row.dpr,
          });
        }
      };

      // With no program holding the mouse, a plain drag selects. The grid
      // reads the line before the mouse request after it, so the mouse on
      // says the line is in; the prompt the interrupt brings back turns it
      // off again.
      await typeLine(
        "clear; printf 'a plain drag selects\\n\\033[?1000h'; sleep 600",
      );
      await waitMouse(true, "the printed line, then the program's mouse on");
      await interrupt();
      await waitMouse(false, "the prompt back, the mouse off");
      const plain = await wd.until("the terminal's first row", firstRow);
      await landsOnGrid(plain);
      await appKitDrag(plain);
      expect(await menuCopy("BEFORE")).toBe("a plain drag selects");
      // As Claude Code does: every button reported, and output still coming.
      await typeLine(
        "clear; printf 'select THIS WORD here\\n\\033[?1002h\\033[?1006h'; for i in 1 2 3 4 5; do sleep 1; printf 'tick %s\\n' $i; done; sleep 600",
      );
      await waitMouse(true, "the program's mouse on");
      const row = await wd.until("the terminal's first row", firstRow);

      // AppKit's own drag goes to the program: nothing is selected to copy.
      await landsOnGrid(row);
      await appKitDrag(row);
      expect(await menuCopy("BEFORE")).toBe("BEFORE");

      // Option-drag selects the row, and Copy copies it.
      await optionDrag(row);
      await shot("option-drag-selected");
      expect(await menuCopy("BEFORE")).toBe("select THIS WORD here");

      // The program's ticks of output arrive; the selection stays.
      const selectedAt = await lastOutput();
      await wd.until(
        "more output after the selection",
        async () => ((await lastOutput()) > selectedAt ? true : null),
        10_000,
      );
      await shot("selected-after-output");
      expect(await menuCopy("BEFORE")).toBe("select THIS WORD here");
    }, 120_000);
  },
);
