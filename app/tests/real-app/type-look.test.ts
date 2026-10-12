import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { decodePng, inkRuns, type Pixels } from "./png";
import { OPEN_PALETTE, WebDriver } from "./webdriver";

/**
 * WHAT A PERSON SEES OF EACH TEXT ROLE, ON THE REAL DESKTOP APP (DL-608 item
 * 4): each role's glyphs and lines are measured off a screenshot of the real
 * window, not only read from computed styles. A capital H is drawn twice per
 * role, at the normal and the bold weight; its ink gives the glyph height and
 * the step between its two lines gives the line height. The board's own texts
 * are measured the same way, against the role they name.
 *
 * Opt-in like every test that opens a window: it needs a desktop built with
 * the `wdio` feature, running in the background, its board seeded with the
 * cards `CARDS` names. Without it this reports SKIP. The gate runs it through
 * `src-tauri/tests/real_app_type_look.rs`, which seeds them; by hand on a lane
 * app, `lanes.py board-seed` does.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_HOME       the app's HOME, which its file list opens on
 *   HYLLA_REALAPP_SHOTS      where the measurements and screenshots go
 *   HYLLA_REALAPP_PICTURES   where the labelled pictures for the developer go
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const HOME = process.env.HYLLA_REALAPP_HOME;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const PICTURES = process.env.HYLLA_REALAPP_PICTURES;

/** The seeded cards' titles, each starting with a capital the reader measures. */
export const CARDS = {
  attention: "Have a look: this asks you",
  quiet: "Holds nothing for you",
  markdown: "How bold reads",
} as const;

const ROLES = ["small", "body", "section", "panel", "page"] as const;
type Role = (typeof ROLES)[number];

/** What the settings window writes and every window reads. */
const KEYS = [
  "fontSize",
  "codeFontWeight",
  "boldStep",
  "uiFontFamily",
  "codeFontFamily",
  "surfaceFontSizes",
] as const;

/** What a window reads for each of `KEYS` that nobody saved (`DEFAULT_PREFERENCES`). */
const SHIPPED: Record<string, unknown> = {
  fontSize: 12,
  codeFontWeight: "300",
  boldStep: 100,
  uiFontFamily: "",
  codeFontFamily: "",
  surfaceFontSizes: {},
};

type Probe = {
  role: Role;
  bold: boolean;
  box: { left: number; top: number; width: number; height: number };
  px: number;
  line: number;
};

type Glyph = { cap: number; pitch: number | null; runs: number };

describe.skipIf(WEBDRIVER === undefined)(
  "what a person sees of each text role",
  () => {
    let wd: WebDriver;
    let main = "";
    const before: Record<string, unknown> = {};

    const save = async (key: string, value: unknown) => {
      const done =
        value === null
          ? await wd.invoke("hylla_app_store_delete", {
              store: "settings",
              key,
            })
          : await wd.invoke("hylla_app_store_set", {
              store: "settings",
              key,
              value,
            });
      expect(done, `${key} saved`).toHaveProperty("ok");
      // A deleted key reads as its shipped value, which is what windows hear.
      await wd.invoke("plugin:event|emit", {
        event: "hylla://prefs-changed",
        payload: { key, value: value ?? SHIPPED[key] },
      });
    };

    const settled = (what: string) =>
      wd.until(`settled: ${what}`, async () =>
        (await wd.run<number>(
          `return document.getAnimations()
           .filter((a) => a.playState === "running" && a.effect?.getComputedTiming().iterations !== Infinity)
           .length;`,
        )) === 0
          ? true
          : null,
      );

    /** Two painted frames, so a screenshot shows what the DOM now holds. */
    const painted = async () => {
      const ok = await wd.runAsync<boolean>(
        `const done = arguments[arguments.length - 1];
       requestAnimationFrame(() => requestAnimationFrame(() => done(true)));
       setTimeout(() => done(false), 3000);`,
      );
      if (!ok) throw new Error("the window is not painting");
    };

    async function picture(dir: string | undefined, name: string) {
      if (!dir) return;
      await painted();
      mkdirSync(dir, { recursive: true });
      writeFileSync(path.join(dir, `${name}.png`), await wd.screenshot());
    }

    /** The window at `base` px, weight `weight`, bold step `step`. */
    async function look(base: number, weight: string, step: number) {
      await save("fontSize", base);
      await save("codeFontWeight", weight);
      await save("boldStep", step);
      const bold = String(
        Math.min((weight === "normal" ? 400 : Number(weight)) + step, 900),
      );
      await wd.until(
        `the window at ${base} px, ${weight} + ${step}`,
        async () =>
          (await wd.run<boolean>(
            `const s = getComputedStyle(document.documentElement);
         return s.getPropertyValue("--fs-body").trim() === arguments[0] &&
           s.getPropertyValue("--weight-bold").trim() === arguments[1];`,
            `${base}px`,
            bold,
          ))
            ? true
            : null,
      );
      await settled(`${base} px`);
    }

    /** The screenshot's pixels and how many device px make one CSS px. */
    async function screen(): Promise<{ px: Pixels; scale: number }> {
      await painted();
      const png = await wd.screenshot();
      const px = decodePng(png);
      const width = await wd.run<number>("return window.innerWidth;");
      return { px, scale: px.width / width };
    }

    /** The glyph height and line step of the ink in `box`. */
    function glyph(
      shot: { px: Pixels; scale: number },
      box: Probe["box"],
    ): Glyph {
      const runs = inkRuns(shot.px, box, shot.scale);
      const first = runs[0];
      if (first === undefined) return { cap: 0, pitch: null, runs: 0 };
      return {
        cap: (first.bottom - first.top) / shot.scale,
        pitch:
          runs[1] === undefined ? null : (runs[1].top - first.top) / shot.scale,
        runs: runs.length,
      };
    }

    beforeAll(async () => {
      if (SHOTS) mkdirSync(SHOTS, { recursive: true });
      wd = await WebDriver.open(WEBDRIVER as string);
      await wd.until("the IPC bridge in the page", async () =>
        (await wd.run<boolean>(
          "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
        ))
          ? true
          : null,
      );
      main = await wd.windowHandle();
      for (const key of KEYS) {
        const got = await wd.invoke("hylla_app_store_get", {
          store: "settings",
          key,
        });
        before[key] = "ok" in got ? got.ok : null;
      }
      await save("surfaceFontSizes", {});
    }, 60_000);

    afterAll(async () => {
      if (wd === undefined) return;
      await wd.switchTo(main);
      for (const key of KEYS) await save(key, before[key] ?? null);
      await wd.close();
    });

    it("each role's glyphs and lines are the height its size gives, bold no taller", async () => {
      const table: Record<string, unknown> = {};
      for (const [base, weight, step] of [
        [11, "300", 100],
        [16, "300", 100],
      ] as const) {
        await look(base, weight, step);
        // Drawn by the app's own role classes, over everything, on the
        // window's own background.
        const probes = await wd.run<Probe[]>(
          `document.getElementById("realapp-type-probe")?.remove();
         const box = document.createElement("div");
         box.id = "realapp-type-probe";
         box.style.cssText = "position:fixed;left:0;top:0;z-index:2147483647;" +
           "display:flex;gap:24px;align-items:flex-start;padding:12px;" +
           "background:var(--background);color:var(--foreground)";
         for (const role of arguments[0]) for (const bold of [false, true]) {
           const d = document.createElement("div");
           d.className = "text-" + role;
           d.style.whiteSpace = "pre";
           d.style.fontWeight = bold ? "var(--weight-bold)" : "var(--weight-normal)";
           d.textContent = "H\\nH";
           box.append(d);
         }
         document.body.append(box);
         return [...box.children].map((d, i) => {
           const r = d.getBoundingClientRect();
           const cs = getComputedStyle(d);
           return {
             role: arguments[0][Math.floor(i / 2)],
             bold: i % 2 === 1,
             box: { left: r.left, top: r.top, width: r.width, height: r.height },
             px: parseFloat(cs.fontSize),
             line: parseFloat(cs.lineHeight),
           };
         });`,
          [...ROLES],
        );
        const shot = await screen();
        if (SHOTS) {
          mkdirSync(SHOTS, { recursive: true });
          writeFileSync(
            path.join(SHOTS, `type-probes-${base}-${weight}.png`),
            await wd.screenshot(),
          );
        }
        await wd.run(
          'document.getElementById("realapp-type-probe")?.remove();',
        );
        const read = probes.map((p) => ({ ...p, ...glyph(shot, p.box) }));
        const at = `base ${base}`;
        // The instrument saw both lines of every probe, or it measured nothing.
        expect(
          read.filter((r) => r.runs !== 2).map((r) => `${r.role} ${r.bold}`),
          `${at}: probes without two lines of ink`,
        ).toEqual([]);
        const device = 1 / shot.scale;
        const normal = (role: Role) =>
          read.find((r) => r.role === role && !r.bold) as (typeof read)[number];
        // The glyph's share of its size, read off the body role.
        const share = normal("body").cap / normal("body").px;
        expect(share, `${at}: cap height over size`).toBeGreaterThan(0.55);
        expect(share).toBeLessThan(0.85);
        for (const r of read) {
          const name = `${at}, ${r.role}${r.bold ? " bold" : ""}`;
          // The step between two lines is the role's line height.
          expect(
            Math.abs((r.pitch ?? 0) - r.line),
            `${name}: line ${r.pitch} drawn, ${r.line} set`,
          ).toBeLessThanOrEqual(device + 0.01);
          // The glyph is as tall as its size gives, to a CSS pixel.
          expect(
            Math.abs(r.cap - share * r.px),
            `${name}: glyph ${r.cap}, size ${r.px}`,
          ).toBeLessThanOrEqual(1);
          // Bold is thicker, never taller (DL-598 item 3).
          if (r.bold) {
            expect(
              Math.abs(r.cap - normal(r.role).cap),
              `${name}: taller than its normal weight`,
            ).toBeLessThanOrEqual(device + 0.01);
          }
        }
        // Each larger role draws a taller glyph.
        for (let i = 1; i < ROLES.length; i++) {
          expect(
            normal(ROLES[i]).cap,
            `${at}: ${ROLES[i]} taller than ${ROLES[i - 1]}`,
          ).toBeGreaterThanOrEqual(normal(ROLES[i - 1]).cap);
        }
        table[at] = read.map((r) => ({
          role: r.role,
          bold: r.bold,
          size: r.px,
          glyph: r.cap,
          lineSet: r.line,
          lineDrawn: r.pitch,
        }));
      }
      // A larger base draws every glyph taller, by its share.
      const of = (at: string, role: Role) =>
        (
          table[at] as {
            role: Role;
            bold: boolean;
            glyph: number;
            size: number;
          }[]
        ).find((r) => r.role === role && !r.bold);
      for (const role of ROLES) {
        const small = of("base 11", role);
        const big = of("base 16", role);
        expect(big?.glyph ?? 0, role).toBeGreaterThan(small?.glyph ?? 0);
      }
      if (SHOTS) {
        writeFileSync(
          path.join(SHOTS, "type-glyphs.json"),
          JSON.stringify(table, null, 2),
        );
      }
    }, 120_000);

    it("the board's texts draw the glyph their role gives: column, title, cards", async () => {
      const out: Record<string, unknown> = {};
      for (const base of [11, 16]) {
        await look(base, "300", 100);
        if (
          (await wd.find('[data-font-surface="board"] [data-column-label]')) ===
          null
        )
          await palette("Open the board");
        await wd.until("the seeded cards on the board", async () =>
          (await wd.run<boolean>(
            `return [...document.querySelectorAll("[data-board-card-id]")]
             .some((c) => c.textContent.includes(arguments[0]));`,
            CARDS.quiet,
          ))
            ? true
            : null,
        );
        await settled("board");
        const at = `base ${base}`;
        // Each text's first letter, measured on its own: at a large base a
        // column can be taller than the panel, and bringing one card into view
        // scrolls the column's name out of it.
        const read: {
          what: string;
          box: Probe["box"];
          px: number;
          weight: number;
          attention: boolean;
          cap: number;
          runs: number;
        }[] = [];
        let scale = 1;
        for (const what of [
          "column",
          "panel title",
          "quiet card",
          "attention card",
        ] as const) {
          // Its box, its size, its weight, and whether it needs attention,
          // once the text is in view; and what is drawn over its middle.
          const letter = await wd.run<{
            what: string;
            box: Probe["box"];
            px: number;
            weight: number;
            attention: boolean;
            uncovered: boolean;
          }>(
            `const [what, quiet, attention] = arguments;
           const board = document.querySelector('[data-font-surface="board"]');
           const card = (title) => [...board.querySelectorAll("[data-board-card-id]")]
             .find((c) => c.textContent.includes(title));
           const el = {
             "column": () => board.querySelector("[data-column-label]"),
             "panel title": () => board.querySelector("[data-board-header] [data-panel-title]"),
             "quiet card": () => card(quiet),
             "attention card": () => card(attention),
           }[what]();
           if (!el) return { what };
           el.scrollIntoView({ block: "center", inline: "nearest" });           const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
           for (let n = walk.nextNode(); n; n = walk.nextNode()) {
             const i = n.textContent.search(/[A-Z]/);
             if (i < 0) continue;
             const range = document.createRange();
             range.setStart(n, i);
             range.setEnd(n, i + 1);
             const r = range.getBoundingClientRect();
             const cs = getComputedStyle(n.parentElement);
             const x = r.left + r.width / 2;
             const hits = [r.top + 1, r.top + r.height / 2, r.bottom - 1]
               .map((y) => document.elementFromPoint(x, y));
             return { what, box: { left: r.left, top: r.top, width: r.width, height: r.height },
               px: parseFloat(cs.fontSize), weight: parseFloat(cs.fontWeight),
               attention: n.parentElement.closest("[data-attention]") !== null,
               uncovered: hits.every((h) => h !== null && el.contains(h)) };
           }
           return { what };`,
            what,
            CARDS.quiet,
            CARDS.attention,
          );
          // The instrument reads ink only where the letter is drawn whole.
          expect(
            letter.uncovered,
            `${at}: ${what}'s first letter in view, nothing over it`,
          ).toBe(true);
          const shot = await screen();
          if (SHOTS) {
            writeFileSync(
              path.join(
                SHOTS,
                `type-board-${base}-${what.replace(" ", "-")}.png`,
              ),
              await wd.screenshot(),
            );
          }
          scale = shot.scale;
          read.push({ ...letter, ...glyph(shot, letter.box) });
        }
        out[at] = read;
        const byWhat = (w: string) =>
          read.find((r) => r.what === w) as (typeof read)[number];
        for (const r of read) {
          expect(r.runs, `${at}: ${r.what} has ink`).toBeGreaterThan(0);
        }
        // The same glyph share as the probes, to a CSS pixel, for each text's
        // own size: a column name is a section, the title a panel title, and a
        // card body text.
        const share = byWhat("quiet card").cap / byWhat("quiet card").px;
        for (const r of read) {
          expect(
            Math.abs(r.cap - share * r.px),
            `${at}: ${r.what} glyph ${r.cap} at ${r.px} px`,
          ).toBeLessThanOrEqual(1);
        }
        expect(byWhat("column").px).toBe(Math.round(base * 1.15));
        expect(byWhat("panel title").px).toBe(Math.round(base * 1.3));
        // The card that needs attention is bold and no taller than the quiet one.
        expect(byWhat("attention card").attention).toBe(true);
        expect(byWhat("attention card").weight).toBeGreaterThan(
          byWhat("quiet card").weight,
        );
        expect(
          Math.abs(byWhat("attention card").cap - byWhat("quiet card").cap),
        ).toBeLessThanOrEqual(1 / scale + 0.01);
      }
      if (SHOTS) {
        writeFileSync(
          path.join(SHOTS, "type-board-glyphs.json"),
          JSON.stringify(out, null, 2),
        );
      }
    }, 120_000);

    /**
     * The pictures the developer picks the shipped bold step from (DL-609 item
     * 2): his own look, 11 px at weight 300 in his fonts, with bold at 400, 500
     * and 600, each showing the same views.
     */
    it.skipIf(PICTURES === undefined)(
      "pictures: 11 px, weight 300, bold at 400, 500 and 600",
      async () => {
        await save("uiFontFamily", "Iosevka Nerd Font");
        await save("codeFontFamily", "Iosevka Nerd Font Mono");
        // A few files in the folder the file list opens on, for the pictures.
        if (HOME) {
          const lane = path.join(HOME, "workspace");
          const demo = existsSync(lane) ? lane : HOME;
          for (const dir of ["docs", "src"]) {
            mkdirSync(path.join(demo, dir), { recursive: true });
          }
          writeFileSync(path.join(demo, "README.md"), "# Demo\n");
          writeFileSync(path.join(demo, "docs", "guide.md"), "# Guide\n");
          writeFileSync(path.join(demo, "src", "main.ts"), "export {};\n");
          await wd.until("the files in the file list", () =>
            wd.find('[role="tree"] [data-fs-path]'),
          );
        }
        for (const step of [100, 200, 300]) {
          const label = `desktop-11px-w300-bold${300 + step}`;
          await wd.switchTo(main);
          await look(11, "300", step);
          if (
            (await wd.find(
              '[data-font-surface="board"] [data-column-label]',
            )) === null
          )
            await palette("Open the board");
          await settled("board");
          await picture(PICTURES, `${label}-1-board-and-files`);

          // A Markdown card with bold in it, opened.
          await wd.click(
            await wd.until("the Markdown card", async () =>
              (await wd.run<boolean>(
                `const c = [...document.querySelectorAll("[data-board-card-id]")]
                 .find((c) => c.textContent.includes(arguments[0]));
               c?.setAttribute("data-realapp-md-card", "");
               return c !== undefined;`,
                CARDS.markdown,
              ))
                ? wd.find("[data-realapp-md-card]")
                : null,
            ),
          );
          await wd.until("the card open", () =>
            wd.find('[data-testid="kanban-card-detail"]'),
          );
          // Its text shows once Details is open: open as a card with no
          // comment opens (DL-613), else opened here.
          const detailsState = await wd.until("the card's Details bar", () =>
            wd.run<string | null>(
              `const b = [...document.querySelectorAll('[data-testid="kanban-card-detail"] [aria-expanded]')]
                 .find((b) => /details/i.test((b.getAttribute("aria-label") ?? "") + b.textContent));
               b?.setAttribute("data-realapp-details", "");
               return b?.getAttribute("aria-expanded") ?? null;`,
            ),
          );
          if (detailsState === "false")
            await wd.click(
              await wd.until("the Details bar", () =>
                wd.find("[data-realapp-details]"),
              ),
            );
          await wd.until("the card's text shown", async () =>
            (await wd.run<boolean>(
              `return [...document.querySelectorAll('[data-testid="kanban-card-detail"] [data-streamdown="strong"]')]
                 .some((s) => s.getClientRects().length > 0);`,
            ))
              ? true
              : null,
          );
          await settled("details");
          await settled("card");
          await picture(PICTURES, `${label}-2-markdown-card`);
          await wd.click(
            await wd.until("the card's back arrow", () =>
              wd.find('[data-testid="kanban-card-back"]'),
            ),
          );
          await wd.until("the board again", async () =>
            (await wd.find('[data-testid="kanban-card-detail"]')) === null
              ? true
              : null,
          );

          // Settings, General.
          const opened = await wd.invoke("open_settings_window", {
            tab: "general",
          });
          expect(opened, "Settings opened").toHaveProperty("ok");
          await wd.windowShowing(/settings\.html$/);
          await wd.until("General drawn", () =>
            wd.find('[data-testid="global-fonts"]'),
          );
          await wd.run(
            `document.querySelector('[data-testid="global-fonts"]').scrollIntoView({ block: "start" });`,
          );
          await settled("settings");
          await picture(PICTURES, `${label}-3-settings-general`);
          await wd.switchTo(main);
        }
      },
      240_000,
    );

    /** Runs `command` from the main window's palette, as a person does. */
    async function palette(command: string): Promise<void> {
      await wd.switchTo(main);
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
      await wd.type(box, command);
      await wd.until(`"${command}" in the palette`, async () =>
        (await wd.run<boolean>(
          `return [...document.querySelectorAll('[role="option"]')]
           .some((o) => (o.textContent ?? "").includes(arguments[0]));`,
          command,
        ))
          ? true
          : null,
      );
      // WebDriver's Enter.
      await wd.press("");
    }
  },
);
