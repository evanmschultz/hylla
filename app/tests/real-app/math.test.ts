import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

/**
 * MATH IN CARD TEXT ON THE REAL DESKTOP APP: a card made through New card,
 * its `$$` formulas drawn by the real WKWebView as MathML. The browser tier
 * measures the same shapes, but only this engine, with the app's own CSS and
 * theme, is what a person reads.
 *
 * Opt-in, as every test that opens a window is: it needs a desktop built with
 * the `wdio` feature, running in the background (`lanes.py app <job> --wdio`).
 * Without it this reports SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

const DETAIL = '[data-testid="kanban-card-detail"]';
/** AppKit's virtual key for Tab. */
const KVK_TAB = 48;
/** Where the app writes AppKit's report on a native key. */
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-math-native-${process.pid}.json`,
);
/** A scrollbar thin enough to stay quiet and wide enough to see and drag. */
const MIN_SCROLLBAR_PX = 6;

const FORMULAS = {
  matrix: String.raw`\begin{pmatrix}1 & 2 & 3\\ 4 & 5 & 6\\ 7 & 8 & 9\end{pmatrix}`,
  ruled: String.raw`\left[\begin{array}{c|c}1 & 2\\ \hline 3 & 4\end{array}\right]`,
  align: String.raw`\begin{align}a &= b + c\\ ccc &= d\end{align}`,
  cases: String.raw`f(x)=\begin{cases}1 & x>0\\ 0 & \text{otherwise}\end{cases}`,
  limits: String.raw`\sum_{i=1}^{n} \frac{i^2}{n+1}`,
  wide: Array.from({ length: 80 }, (_, i) => `x_{${i}}`).join(" + "),
};
const BODY = [
  "Formulas, as a person pastes them.",
  ...Object.values(FORMULAS).map((tex) => `$$\n${tex}\n$$`),
  "After the formulas.",
].join("\n\n");

/** The block whose source annotation holds `tex`, marked for `find`. */
const MARK = (name: string) => `[data-realapp-math="${name}"]`;

describe.skipIf(WEBDRIVER === undefined)(
  "math in card text on the real desktop app",
  () => {
    let wd: WebDriver;
    const stamp = Date.now().toString(36);
    let stored: string | null = null;

    async function shot(name: string): Promise<void> {
      if (!SHOTS) return;
      mkdirSync(SHOTS, { recursive: true });
      writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
    }

    /** The window's theme, set as a change heard from the Settings window. */
    async function theme(mode: string): Promise<void> {
      const sent = await wd.invoke("plugin:event|emit", {
        event: "hylla://prefs-changed",
        payload: { key: "theme", value: mode },
      });
      if (!("ok" in sent)) throw new Error(`theme ${mode}: ${sent.err}`);
      if (mode !== "light" && mode !== "dark") return;
      await wd.until(`the ${mode} theme`, async () =>
        (await wd.run<boolean>(
          "return document.documentElement.classList.contains(arguments[0]);",
          mode,
        ))
          ? true
          : null,
      );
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
      stored = await wd.run<string | null>(
        "return window.localStorage.getItem('hylla-ui-theme-shadow');",
      );
    }, 60_000);

    afterAll(async () => {
      if (wd) await theme(stored ?? "system").catch(() => undefined);
      await wd?.close();
    });

    it("draws matrix rows apart, array rules, aligned = signs, and a wide formula's cue: light and dark", async () => {
      // New card, as a person makes one.
      if (!(await wd.find("[data-board-page]"))) {
        const tab = await wd.hyllaTab("Board");
        const open = await wd
          .until(
            "the board, unfolded",
            () => wd.find("[data-board-page]"),
            2_000,
          )
          .catch(() => null);
        if (open === null) await wd.click(tab);
        await wd.until("the board in the page", () =>
          wd.find("[data-board-page]"),
        );
      }
      for (let i = 0; i < 6 && (await wd.find(DETAIL)); i++)
        await wd.click(
          await wd.until("Back", () =>
            wd.find('[data-testid="kanban-card-back"]'),
          ),
        );
      await wd.click(
        await wd.until("New card", () =>
          wd.find('[data-testid="kanban-new-card-open"]'),
        ),
      );
      const form = '[data-testid="kanban-new-card-form"]';
      const title = `Math seen ${stamp}`;
      await wd.run(
        `const label = [...document.querySelectorAll(arguments[0] + ' label')].find((l) => l.textContent === "Title");
         label && document.getElementById(label.htmlFor)?.setAttribute("data-realapp-title", "");
         return true;`,
        form,
      );
      await wd.type(
        await wd.until("the Title box", () => wd.find("[data-realapp-title]")),
        title,
      );
      const box = await wd.until("the Details box", () =>
        wd.find(`${form} textarea`),
      );
      await wd.type(box, BODY);
      expect(
        await wd.run<string>(
          "return document.querySelector(arguments[0]).value;",
          `${form} textarea`,
        ),
      ).toBe(BODY);
      await wd.click(
        await wd.until("Create card", () =>
          wd.find(`${form} button[type="submit"]`),
        ),
      );

      // The new card, opened from the board with its details unfolded.
      const card = await wd.until(
        "the new card on the board",
        () =>
          wd.run<string | null>(
            `const c = [...document.querySelectorAll("[data-board-card-id]")]
               .find((c) => c.textContent.includes(arguments[0]));
             if (!c) return null;
             c.setAttribute("data-realapp-card", "");
             return c.getAttribute("data-board-card-id");`,
            title,
          ),
        30_000,
      );
      if ((await wd.find(DETAIL)) === null)
        await wd.click(
          await wd.until("the card", () => wd.find("[data-realapp-card]")),
        );
      await wd.until("the card open", async () =>
        (await wd.run<string | null>(
          "return document.querySelector(arguments[0])?.dataset.cardId ?? null;",
          DETAIL,
        )) === card
          ? true
          : null,
      );
      const folded = await wd.until("the details arrow", () =>
        wd.run<string | null>(
          `const b = document.querySelector(arguments[0] + ' button[aria-label="Show details"], ' + arguments[0] + ' button[aria-label="Hide details"]');
           if (!b) return null;
           b.setAttribute("data-realapp-unfold", "");
           return b.getAttribute("aria-expanded");`,
          DETAIL,
        ),
      );
      if (folded === "false")
        await wd.click(
          await wd.until("the details arrow", () =>
            wd.find("[data-realapp-unfold]"),
          ),
        );
      const count = await wd.until(
        "every formula drawn",
        async () => {
          const n = await wd.run<number>(
            `const blocks = [...document.querySelectorAll(arguments[0] + " [data-math-block]")];
             for (const [name, tex] of Object.entries(arguments[1])) {
               const b = blocks.find((b) => b.querySelector("annotation")?.textContent?.trim() === tex);
               b?.setAttribute("data-realapp-math", name);
             }
             return document.querySelectorAll("[data-realapp-math]").length;`,
            DETAIL,
            FORMULAS,
          );
          return n === Object.keys(FORMULAS).length ? n : null;
        },
        30_000,
      );
      expect(count).toBe(6);

      // The space between one row's glyphs and the next, in CSS pixels.
      const rowGaps = await wd.run<number[]>(
        `const el = document.querySelector(arguments[0]);
         const box = (n) => n.getBoundingClientRect();
         return [...el.querySelectorAll("mtable")].flatMap((table) => {
           const rows = [...table.children].filter((r) => r.localName === "mtr");
           const ink = rows.map((row) => {
             const g = [...row.querySelectorAll("mi, mn, mo, mtext")].map(box);
             return { top: Math.min(...g.map((r) => r.top)), bottom: Math.max(...g.map((r) => r.bottom)) };
           });
           return ink.slice(1).map((row, i) => row.top - ink[i].bottom);
         });`,
        MARK("matrix"),
      );
      expect(rowGaps).toHaveLength(2);
      for (const gap of rowGaps)
        expect(gap, "matrix row gap").toBeGreaterThan(0);

      // The array's `|` and `\hline`, drawn as borders on its cells.
      const rules = await wd.run<{ column: boolean; row: boolean }>(
        `const parts = [...document.querySelector(arguments[0]).querySelectorAll("mtable, mtr, mtd")].map((n) => getComputedStyle(n));
         const w = (v) => Number.parseFloat(v) || 0;
         return {
           column: parts.some((s) => (w(s.borderLeftWidth) > 0 && s.borderLeftStyle !== "none") || (w(s.borderRightWidth) > 0 && s.borderRightStyle !== "none")),
           row: parts.some((s) => (w(s.borderTopWidth) > 0 && s.borderTopStyle !== "none") || (w(s.borderBottomWidth) > 0 && s.borderBottomStyle !== "none")),
         };`,
        MARK("ruled"),
      );
      expect(rules).toEqual({ column: true, row: true });

      // Each numbered row's `=` starts at the same place.
      const equals = await wd.run<number[]>(
        `return [...document.querySelector(arguments[0]).querySelectorAll("mtr")].map((row) => {
           const mo = [...row.querySelectorAll("mo")].find((m) => m.textContent === "=");
           return mo ? mo.getBoundingClientRect().left : Number.NaN;
         });`,
        MARK("align"),
      );
      expect(equals).toHaveLength(2);
      expect(Math.abs(equals[0] - equals[1])).toBeLessThanOrEqual(1);

      // The wide formula says it scrolls: more to its right, and a drawn bar.
      const cue = () =>
        wd.run<{ more: string; mask: string; bar: number }>(
          `const el = document.querySelector(arguments[0]);
           const s = getComputedStyle(el);
           const b = Number.parseFloat(s.borderTopWidth) + Number.parseFloat(s.borderBottomWidth);
           return {
             more: el.getAttribute("data-more") ?? "",
             mask: s.maskImage || s.webkitMaskImage || "none",
             bar: el.offsetHeight - el.clientHeight - b,
           };`,
          MARK("wide"),
        );
      const wide = await cue();
      expect(wide.more).toBe("x");
      expect(wide.mask).toContain("gradient");
      expect(wide.bar).toBeGreaterThanOrEqual(MIN_SCROLLBAR_PX);

      const scrollTo = (name: string) =>
        wd.run(
          `document.querySelector(arguments[0]).scrollIntoView({ block: "center" }); return true;`,
          MARK(name),
        );
      for (const mode of ["light", "dark"] as const) {
        await theme(mode);
        await scrollTo("matrix");
        await shot(`math-1-matrix-rules-${mode}`);
        await scrollTo("cases");
        await shot(`math-2-align-cases-limits-${mode}`);
        await scrollTo("wide");
        await shot(`math-3-wide-cue-${mode}`);
      }
    }, 240_000);

    // Runs on the card the test above left open.
    it("rings a focused wide formula and drops its fade", async ({ skip }) => {
      // A window behind other work has no keyboard focus, and then WebKit
      // matches no `:focus-visible`: the ring cannot be judged there at all.
      skip(
        !(await wd.run<boolean>("return document.hasFocus();")),
        "the app window has no keyboard focus, so no ring can show",
      );
      // Tab from the formula before it, as the keyboard reaches it.
      await wd.run(
        "document.querySelector(arguments[0]).focus(); return true;",
        MARK("limits"),
      );
      await wd.nativeInput(NATIVE_REPORT, {
        kind: "key",
        chars: "\t",
        key_code: KVK_TAB,
        window: "main",
      });
      const ring = await wd.until("the wide formula focused", () =>
        wd.run<{
          window: boolean;
          focused: boolean;
          visible: boolean;
          outline: string;
          width: number;
          mask: string;
        } | null>(
          `const el = document.querySelector(arguments[0]);
           if (document.activeElement !== el) return null;
           const s = getComputedStyle(el);
           return {
             window: document.hasFocus(),
             focused: true,
             visible: el.matches(":focus-visible"),
             outline: s.outlineStyle,
             width: Number.parseFloat(s.outlineWidth),
             mask: s.maskImage || s.webkitMaskImage || "none",
           };`,
          MARK("wide"),
        ),
      );
      for (const mode of ["light", "dark"] as const) {
        await theme(mode);
        await shot(`math-4-wide-focused-${mode}`);
      }
      expect(ring).toEqual({
        window: true,
        focused: true,
        visible: true,
        outline: "solid",
        width: 2,
        mask: "none",
      });
    }, 240_000);
  },
);
