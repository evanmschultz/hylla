import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { OPEN_PALETTE, WebDriver } from "./webdriver";

/**
 * A TERMINAL THAT MUST OUTLIVE WHAT GOES WRONG AROUND ITS SHELL, on the real
 * desktop app and its own terminal service:
 *
 * - a program that reads no typing for longer than the input timeout loses
 *   only that typing: the pane says so, and the same shell takes typing again;
 * - a reloaded page whose first reattach fails, while the shell still runs,
 *   starts no second shell: the pane says it could not be read, and Try again
 *   takes back that same shell.
 *
 * The shell's own output is drawn by WebGL, so what it printed is checked in a
 * file it writes, and the words the pane says are read in the screenshots.
 *
 * Opt-in: it needs a desktop built with the `wdio` feature, which carries the
 * one-shot reattach fault (`src-tauri/src/wdio_fault.rs`). Without it, SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_SHOTS      where screenshots and the shell's marks go
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

/** The shipped `terminal_sessions.json` `input_timeout_ms`. */
const INPUT_TIMEOUT_MS = 10_000;
/** AppKit's virtual keys for Tab and Return. */
const KVK_TAB = 48;
const KVK_RETURN = 36;
/** Where the app writes AppKit's report on a native key. */
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-terminal-stall-native-${process.pid}.json`,
);

type Session = { id: number; shellPid: number; ended: number | null };

describe.skipIf(WEBDRIVER === undefined || SHOTS === undefined)(
  "a terminal on the real desktop app keeps its shell",
  () => {
    let wd: WebDriver;
    let main: string;
    const marks = path.join(SHOTS ?? "", "marks");

    async function shot(name: string): Promise<void> {
      // Two frames: what the page just changed is drawn.
      await wd.runAsync(
        "const done = arguments[arguments.length - 1]; requestAnimationFrame(() => requestAnimationFrame(() => done(true)));",
      );
      writeFileSync(
        path.join(SHOTS as string, `terminal-stall-${name}.png`),
        await wd.screenshot(),
      );
    }

    /** `name` again at a phone's width, then the window as it was. */
    async function phoneShot(name: string): Promise<void> {
      const was = await wd.size();
      await wd.setSize(390, 844);
      try {
        await shot(`${name}-phone-width`);
      } finally {
        await wd.setSize(was.width, was.height);
      }
    }

    async function ok(cmd: string, args: Record<string, unknown> = {}) {
      const said = await wd.invoke(cmd, args);
      if (!("ok" in said))
        throw new Error(`${cmd}: ${JSON.stringify(said.err)}`);
      return said.ok;
    }

    const sessions = async () => (await ok("pty_sessions")) as Session[];

    /** A new terminal from the command palette, once its tab shows. */
    async function newTerminal(): Promise<void> {
      await wd.switchTo(main);
      const before = new Set((await sessions()).map((s) => s.id));
      if ((await wd.find(OPEN_PALETTE)) === null)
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
      const box = await wd.until("the palette", () => wd.find(OPEN_PALETTE));
      await wd.type(box, "New terminal");
      await wd.until('"New terminal" in the palette', async () =>
        (await wd.run<boolean>(
          `return [...document.querySelectorAll('[role="option"]')]
             .some((o) => (o.textContent ?? "").includes("New terminal"));`,
        ))
          ? true
          : null,
      );
      await wd.press("");
      await wd.until("the new terminal's shell", async () =>
        (await sessions()).some((s) => !before.has(s.id)) ? true : null,
      );
    }

    /** The terminal the main window's active tab shows. */
    async function shown(): Promise<Session> {
      await wd.switchTo(main);
      const id = await wd.until("a terminal tab showing", async () => {
        const title = await wd.run<string | null>(
          `return document.querySelector('[data-tab-activation][aria-pressed="true"]')?.getAttribute('title') ?? null;`,
        );
        const n = Number(/ (\d+)$/.exec(title ?? "")?.[1]);
        return Number.isInteger(n) ? n : null;
      });
      const s = (await sessions()).find((x) => x.id === id);
      if (!s) throw new Error(`terminal ${id} is not in the computer's list`);
      return s;
    }

    /** `text` typed into the shown terminal, and Enter when `enter`. */
    async function type(text: string, enter: boolean): Promise<void> {
      await wd.switchTo(main);
      const typed = await wd.run<boolean>(
        `// A tab out of sight is only hidden, so it still has an offsetParent.
         const ta = [...document.querySelectorAll('.xterm-helper-textarea')]
           .find((t) => {
             const x = t.closest('.xterm');
             return x?.offsetParent != null && getComputedStyle(x).visibility === 'visible';
           });
         if (!ta) return false;
         ta.focus();
         ta.dispatchEvent(new InputEvent('input',
           { data: arguments[0], inputType: 'insertText', bubbles: true, cancelable: true }));
         if (arguments[1])
           for (const type of ['keydown', 'keyup'])
             ta.dispatchEvent(new KeyboardEvent(type,
               { key: 'Enter', code: 'Enter', keyCode: 13, bubbles: true, cancelable: true }));
         return true;`,
        text,
        enter,
      );
      expect(typed, "a terminal is showing").toBe(true);
    }

    /** Waits for the shell to write `mark` into its file. */
    async function marked(mark: string, ms = 60_000): Promise<void> {
      const file = path.join(marks, mark);
      await wd.until(
        `the shell's mark ${mark}`,
        async () => (existsSync(file) ? true : null),
        ms,
      );
    }

    /** Reloads the page; returns once the new page's bridge answers. */
    async function reload(): Promise<void> {
      await wd.run("window.__realappOldPage = true; return true;");
      await wd.scriptTimeout(1_000);
      try {
        await wd
          .run("setTimeout(() => location.reload(), 0); return true;")
          .catch(() => undefined);
        await wd.until("the reloaded page's bridge", async () =>
          (await wd
            .run<boolean>(
              "return window.__realappOldPage === undefined && typeof window.__TAURI_INTERNALS__?.invoke === 'function';",
            )
            .catch(() => false))
            ? true
            : null,
        );
      } finally {
        await wd.scriptTimeout(30_000);
      }
    }

    const cover = () =>
      wd.run<{ kind: string | null; text: string } | null>(
        `// Seen: the page's own hit test at its middle lands inside it.
         const c = [...document.querySelectorAll('[data-testid="shell-ended"]')]
           .find((e) => {
             const r = e.getBoundingClientRect();
             const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
             return r.width > 0 && hit !== null && e.contains(hit);
           });
         return c ? { kind: c.getAttribute('data-ended'), text: c.textContent ?? '' } : null;`,
      );

    beforeAll(async () => {
      mkdirSync(marks, { recursive: true });
      wd = await WebDriver.open(WEBDRIVER as string);
      await wd.until("the IPC bridge in the page", async () =>
        (await wd.run<boolean>(
          "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
        ))
          ? true
          : null,
      );
      main = await wd.windowShowing(/^\/(index\.html)?$/);
      await shot("0-start");
    }, 90_000);

    afterAll(async () => {
      await wd?.close();
    }, 30_000);

    it("loses only the typing a busy program never read, and keeps its shell", async () => {
      await newTerminal();
      const before = await shown();
      const busyS = (INPUT_TIMEOUT_MS * 2.5) / 1000;
      // Busy past the input timeout, then reading every byte typed: the mark
      // is written only if typing sent after the drop reaches the program.
      // Raw mode bounds the terminal's input queue; `icrnl` keeps Enter a
      // line end for `grep`.
      await type(
        `stty raw icrnl -echo; sleep ${busyS}; cat | (grep -a -m1 -q zq9x && touch '${marks}/got-it'); stty sane`,
        true,
      );
      await new Promise((r) => setTimeout(r, 1_000));
      await type("a".repeat(64 * 1024), false);
      // The daemon drops the paste once the program has read none of it for
      // the input timeout.
      await new Promise((r) => setTimeout(r, INPUT_TIMEOUT_MS + 3_000));
      await shot("1-dropped");
      expect(await cover(), "the pane is not covered as ended").toBeNull();

      await new Promise((r) => setTimeout(r, busyS * 1000));
      await type("zq9x", true);
      await marked("got-it");
      await shot("2-typed-again");
      const after = await shown();
      expect([after.id, after.shellPid, after.ended]).toEqual([
        before.id,
        before.shellPid,
        null,
      ]);
      await ok("pty_end", { id: before.id });
    }, 180_000);

    /**
     * One running shell in a new terminal; `faults` armed; the page reloaded.
     * The pane must say `words` under its cover, start no shell, and take the
     * same shell back on Try again, reached from the keyboard.
     */
    async function failedReattach(
      faults: string[],
      words: string,
      tag: string,
    ): Promise<void> {
      await newTerminal();
      const before = await shown();
      // One shell to reattach, so the one reattach that fails is this one.
      for (const s of await sessions())
        if (s.id !== before.id && s.ended === null)
          await ok("pty_end", { id: s.id });
      await wd.until("one shell left running", async () =>
        (await sessions()).filter((s) => s.ended === null).length === 1
          ? true
          : null,
      );
      const listed = (await sessions()).map((s) => s.id).sort();
      for (const event of faults)
        await ok("plugin:event|emit", { event, payload: null });
      await reload();
      main = await wd.windowShowing(/^\/(index\.html)?$/);
      const covered = await wd.until("the cover", async () => {
        // The reloaded page may open on another tab; the person goes to this
        // terminal's, as they would.
        await wd.run(
          `const t = [...document.querySelectorAll('[data-tab-activation]')]
             .find((t) => (t.getAttribute('title') ?? '').endsWith(' ' + arguments[0]));
           if (t && t.getAttribute('aria-pressed') !== 'true') t.click();
           return true;`,
          before.id,
        );
        const c = await cover();
        if (c !== null) return c;
        const tabs = await wd.run<string[]>(
          `return [...document.querySelectorAll('[data-tab-activation]')]
             .map((t) => (t.getAttribute('aria-pressed') === 'true' ? '*' : '') + t.getAttribute('title'));`,
        );
        throw new Error(`no cover shown; tabs ${JSON.stringify(tabs)}`);
      });
      await shot(`${tag}-covered`);
      await phoneShot(`${tag}-covered`);
      expect(covered.kind).toBe("unread");
      expect(covered.text).toContain(words);
      expect((await sessions()).map((s) => s.id).sort()).toEqual(listed);

      // Reached from the keyboard, as a person without a pointer does: from
      // the cover's detail, one AppKit Tab lands on its button.
      const focusedFrom = await wd.run<string>(
        `// The cover in sight: a tab behind keeps its own, only hidden.
         const c = [...document.querySelectorAll('[data-testid="shell-ended"]')]
           .find((e) => e.offsetParent !== null && getComputedStyle(e).visibility === 'visible');
         const s = c?.querySelector('summary');
         s?.focus();
         if (document.activeElement === s) return 'detail';
         return JSON.stringify({
           summary: !!s,
           active: String(document.activeElement?.outerHTML).slice(0, 80),
           pageFocused: document.hasFocus(),
           visibility: document.visibilityState,
           inert: s?.closest('[inert]')?.outerHTML.slice(0, 120) ?? null,
           covers: [...document.querySelectorAll('[data-testid="shell-ended"]')].map((e) => ({
             ended: e.getAttribute('data-ended'),
             shown: getComputedStyle(e).visibility,
             text: e.textContent?.slice(0, 120),
           })),
         });`,
      );
      expect(focusedFrom, "the cover's detail takes focus").toBe("detail");
      await wd.nativeInput(NATIVE_REPORT, {
        kind: "key",
        chars: "\t",
        key_code: KVK_TAB,
        window: "main",
      });
      const landed = await wd.run<string>(
        `const a = document.activeElement;
         return a?.closest('[data-testid="shell-ended"]') !== null && a?.tagName === 'BUTTON'
           ? 'Try again:' + a.textContent.trim()
           : String(a?.outerHTML).slice(0, 120);`,
      );
      expect(landed).toBe("Try again:Try again");
      // Seen, not only focused: a keyboard user needs the ring. This app runs
      // parked and never takes the keyboard, so its page has no focus and no
      // ring is drawn here. The drawn ring is asserted only where the page has
      // focus; otherwise this checks the button carries the ring default, says
      // the ring was NOT OBSERVED, and the hand-back names that gap.
      const ring = await wd.run<{
        pageFocused: boolean;
        visible: boolean;
        shadow: string;
        ringDefault: boolean;
      }>(
        `const a = document.activeElement;
         return {
           pageFocused: document.hasFocus(),
           visible: a.matches(':focus-visible'),
           shadow: getComputedStyle(a).boxShadow,
           ringDefault: a.getAttribute('data-slot') === 'button'
             && a.className.split(' ').includes('focus-visible:ring-3'),
         };`,
      );
      // Kept beside the screenshots: which of the two was checked, and why.
      writeFileSync(
        path.join(marks, `${tag}-focus-ring.json`),
        JSON.stringify(ring),
      );
      if (ring.pageFocused)
        expect(
          ring.visible && ring.shadow !== "none",
          JSON.stringify(ring),
        ).toBe(true);
      else {
        expect(ring.ringDefault, JSON.stringify(ring)).toBe(true);
        console.warn(
          `NOT OBSERVED: the focus ring on Try again (${tag}): the parked app's page has no focus`,
        );
      }
      await shot(`${tag}-try-again-focused`);
      await wd.nativeInput(NATIVE_REPORT, {
        kind: "key",
        chars: "\r",
        key_code: KVK_RETURN,
        window: "main",
      });
      await wd.until("the cover gone", async () =>
        (await cover()) === null ? true : null,
      );
      await type(`touch '${marks}/${tag}-fresh'`, true);
      await marked(`${tag}-fresh`);
      await shot(`${tag}-taken-back`);
      const after = await shown();
      expect({
        id: after.id,
        pid: after.shellPid,
        ended: after.ended,
        listed: (await sessions()).map((s) => s.id).sort(),
      }).toEqual({ id: before.id, pid: before.shellPid, ended: null, listed });
    }

    it("starts no second shell when a reloaded page's reattach fails, and Try again takes the same one back", async () => {
      await failedReattach(
        ["wdio-fail-next-reattach"],
        "Hylla could not connect to this terminal's shell.",
        "3-attach",
      );
    }, 240_000);

    it("starts no second shell when neither the reattach nor the list answers", async () => {
      await failedReattach(
        ["wdio-fail-next-reattach", "wdio-fail-next-shells-read"],
        "Hylla could not read which shells are still running.",
        "4-list",
      );
    }, 240_000);
  },
);
