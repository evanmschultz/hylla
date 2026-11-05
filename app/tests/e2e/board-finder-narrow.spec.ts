import type { Locator, Page } from "@playwright/test";
import { judgePage } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";

/**
 * Search, sort and filters stay whole in a narrow board panel (Rule Zero;
 * DL-531 item 8): no control runs past the panel's edge, no word is cut or
 * hidden behind an ellipsis, the search box's own words fit it, and every
 * control keeps a full touch target. Checked across panel widths, at the
 * app's largest zoom, and with text made larger.
 *
 * Zoom is the webview's page zoom, which scales CSS px and nothing else, so a
 * panel at zoom `z` is that panel's width over `z` in CSS px with `--app-zoom`
 * at `z` (`useZoom.ts`). Text made larger is a larger root size, as the
 * phone's Text Size sets it.
 *
 * Two surfaces: the live board on the devserver, and the same component
 * mounted alone with every search mode offered, since the devserver ships
 * board embeddings off and so never shows "Search by".
 *
 * The narrowest panel judged is 120 CSS px: the controls' icons and padding
 * alone take about that, so below it a control cannot hold a single letter.
 */

const KANBAN_URL = "/kanban.html";

/** Panel widths in CSS px, narrowest first. */
const WIDTHS = [120, 160, 200, 240, 320, 480] as const;

/** The app's own zoom range ends at 2 (`ZOOM_MAX`). */
const ZOOMS = [1, 2] as const;

/** Larger text, as a phone's Text Size makes it. */
const TEXT_SCALE = 1.5;

/**
 * The finder's own words, each of which must wrap between words. What the
 * reader or the host wrote (a column, an author, an error) may be one word
 * longer than the narrowest panel, and breaks rather than hides.
 */
const APP_WORDS = [
  "Search by:",
  "Words",
  "Meaning",
  "Words and meaning",
  "Sort:",
  "Your order",
  "Newest first",
  "Oldest first",
  "Recently updated",
  "Title A–Z",
  "Best match",
  "Filters",
  "Clear filters",
  "Waiting on you",
  "Has files",
  "Not yet received",
  "All columns",
  "Anyone",
  "Column:",
  "Created by:",
  "Try again",
  "More",
  // The line under the count, each whole on one line.
  "Getting ready…",
  "Not ready.",
  "Search failed.",
  "Meaning off.",
  "Details",
];

/** What the line under the count says, as `LINE_WORDS` in the finder. */
const LINE = {
  gettingReady: "Getting ready…",
  meaningFailed: "Not ready.",
  searchFailed: "Search failed.",
  meaningOff: "Meaning off.",
} as const;

/**
 * A wide face, set where the person's own interface font is set
 * (`--ui-font-family`, which Settings › General writes). Verdana on macOS,
 * DejaVu Sans on Linux: in either, the line's words are wider than the
 * narrowest panel's line, so they must break between words to stay whole.
 */
const WIDE_FONT = 'Verdana, "DejaVu Sans", sans-serif';

/** The interface fonts judged: the app's own, and a wide one. */
const FONTS = [null, WIDE_FONT] as const;

const fontSaid = (font: string | null): string =>
  font === null ? "app font" : "wide font";

interface Look {
  zoom: number;
  text: number;
}

/** Everything in `root` that is cut, hidden or past `[left, right]`. */
async function cuts(root: Locator, left: number, right: number) {
  return root.evaluate(
    (el, [lo, hi, whole]) => {
      const SLACK = 0.5;
      const name = (n: Element): string => {
        const id =
          n.getAttribute("data-testid") ??
          n.getAttribute("aria-label") ??
          n.getAttribute("role") ??
          n.tagName.toLowerCase();
        const words = (n.textContent ?? "").trim().slice(0, 30);
        return words === "" ? id : `${id} "${words}"`;
      };
      // Words kept for a screen reader alone are never drawn.
      const shown = (n: Element): boolean =>
        n.getClientRects().length > 0 &&
        n.closest("[hidden]") === null &&
        n.closest(".sr-only") === null;
      const found: string[] = [];

      // A fold bar's tint and ring start a little left of its words, which
      // keep the text's line (DL-564): into the gutter, by that much only.
      const bleed = (n: Element): number => {
        const bar = n.closest("[data-fold-bar]");
        return bar === null
          ? 0
          : Math.max(0, -Number.parseFloat(getComputedStyle(bar).marginLeft));
      };
      for (const n of [el, ...el.querySelectorAll("*")]) {
        // An icon's own parts are judged as the icon.
        if (!shown(n) || n.parentElement?.closest("svg")) continue;
        const r = n.getBoundingClientRect();
        if (r.width === 0) continue;
        const from = n.matches("[data-fold-bar], [data-fold-press]")
          ? lo - bleed(n)
          : lo;
        if (r.left < from - SLACK || r.right > hi + SLACK)
          found.push(
            `${name(n)} spans ${Math.round(r.left)}..${Math.round(r.right)}, panel ${lo}..${hi}`,
          );
      }

      // Every run of words, against the panel and every box that clips it.
      const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
      for (let t = walk.nextNode(); t !== null; t = walk.nextNode()) {
        const owner = t.parentElement;
        if (
          owner === null ||
          !shown(owner) ||
          (t.textContent ?? "").trim() === ""
        )
          continue;
        const range = document.createRange();
        range.selectNodeContents(t);
        const clips: Element[] = [];
        for (let a: Element | null = owner; a !== null; a = a.parentElement) {
          if (getComputedStyle(a).overflowX !== "visible") clips.push(a);
          if (a === el) break;
        }
        // The app's own words wrap between words, never inside one.
        // A label ending in ":" leads what the reader chose, as a chip's
        // "Column: Backlog" does; only the label is the app's.
        const text = t.textContent ?? "";
        const own = whole.find(
          (w) =>
            text.trim() === w ||
            (w.endsWith(":") && text.trimStart().startsWith(`${w} `)),
        );
        if (own !== undefined)
          for (const m of text.matchAll(/\S+/g)) {
            if (m.index >= text.indexOf(own) + own.length) break;
            const word = document.createRange();
            word.setStart(t, m.index);
            word.setEnd(t, m.index + m[0].length);
            const parts = [...word.getClientRects()].filter((r) => r.width > 0);
            const tops = new Set(parts.map((r) => Math.round(r.top)));
            if (tops.size > 1) {
              const wide = parts.reduce((sum, r) => sum + r.width, 0);
              const room = owner.parentElement?.getBoundingClientRect().width;
              found.push(
                `"${m[0]}" (${Math.ceil(wide)}px) in "${text.trim()}" breaks across lines; its box is ${Math.floor(room ?? 0)}px`,
              );
            }
          }
        for (const r of range.getClientRects()) {
          if (r.width === 0) continue;
          const words = (t.textContent ?? "").trim();
          if (r.left < lo - SLACK || r.right > hi + SLACK)
            found.push(`"${words}" runs past the panel`);
          for (const c of clips) {
            const b = c.getBoundingClientRect();
            if (r.left < b.left - SLACK || r.right > b.right + SLACK)
              found.push(`"${words}" is cut by ${name(c)}`);
          }
        }
      }

      // A box's own words while it is empty. What is typed scrolls with the
      // caret, as in every text box; the placeholder has no caret to follow.
      const ink = document.createElement("canvas").getContext("2d");
      if (ink === null) throw new Error("no 2d canvas to measure words with");
      for (const box of el.querySelectorAll("input")) {
        if (!shown(box) || box.value !== "") continue;
        const words = box.placeholder;
        if (words === "") continue;
        const s = getComputedStyle(box);
        ink.font = s.font;
        const room =
          box.clientWidth -
          Number.parseFloat(s.paddingLeft) -
          Number.parseFloat(s.paddingRight);
        const need = ink.measureText(words).width;
        if (need > room + SLACK)
          found.push(
            `${name(box)} shows "${words}" in ${Math.round(room)}px; it needs ${Math.ceil(need)}px`,
          );
      }

      // Wrapping never costs a control its touch target.
      const probe = document.createElement("div");
      probe.style.height = "var(--touch-target)";
      el.append(probe);
      const targetPx = probe.getBoundingClientRect().height;
      probe.remove();
      for (const c of el.querySelectorAll('button, input, [role="combobox"]')) {
        if (!shown(c)) continue;
        const h = c.getBoundingClientRect().height;
        if (h < targetPx - SLACK)
          found.push(`${name(c)} is ${h}px tall, under ${targetPx}px`);
      }
      if (!(targetPx > 0)) found.push(`touch target unreadable: ${targetPx}`);
      return found;
    },
    [left, right, APP_WORDS] as const,
  );
}

/**
 * What the line under the count draws outside its own box, on more lines than
 * its width needs, or broken inside a word: it holds its height whatever it
 * says, so anything past it would lie over what follows.
 */
async function lineSpills(panel: Locator): Promise<string[]> {
  const line = panel.getByTestId("kanban-search-line");
  if ((await line.count()) === 0) return [];
  return line.evaluate((el) => {
    const SLACK = 0.5;
    const box = el.getBoundingClientRect();
    const out: string[] = [];
    const ink = document.createElement("canvas").getContext("2d");
    if (ink === null) throw new Error("no 2d canvas to measure words with");
    const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let t = walk.nextNode(); t !== null; t = walk.nextNode()) {
      const text = t.textContent ?? "";
      const words = text.trim();
      if (words === "" || t.parentElement === null) continue;
      const range = document.createRange();
      range.selectNodeContents(t);
      const rects = [...range.getClientRects()].filter((r) => r.width > 0);
      // Words that fit the line's width keep one line. Words wider than it,
      // in a wide font, break between words, never inside one.
      const lines = new Set(rects.map((r) => Math.round(r.top))).size;
      if (lines > 1) {
        ink.font = getComputedStyle(t.parentElement).font;
        const need = ink.measureText(words).width;
        if (need <= box.width + SLACK)
          out.push(
            `"${words}" takes ${lines} lines, though it fits one: ${Math.ceil(need)}px in ${Math.floor(box.width)}px`,
          );
      }
      for (const m of text.matchAll(/\S+/g)) {
        const word = document.createRange();
        word.setStart(t, m.index);
        word.setEnd(t, m.index + m[0].length);
        const parts = [...word.getClientRects()].filter((r) => r.width > 0);
        if (new Set(parts.map((r) => Math.round(r.top))).size > 1)
          out.push(`"${m[0]}" in "${words}" breaks inside the word`);
      }
      for (const r of rects)
        if (
          r.top < box.top - SLACK ||
          r.bottom > box.bottom + SLACK ||
          r.left < box.left - SLACK ||
          r.right > box.right + SLACK
        )
          out.push(
            `"${words}" at ${Math.round(r.left)},${Math.round(r.top)}..${Math.round(r.right)},${Math.round(r.bottom)} is outside the line ${Math.round(box.left)},${Math.round(box.top)}..${Math.round(box.right)},${Math.round(box.bottom)}`,
          );
    }
    for (const c of el.querySelectorAll("button")) {
      const r = c.getBoundingClientRect();
      if (r.bottom > box.bottom + SLACK || r.right > box.right + SLACK)
        out.push(`${c.textContent} lies past the line`);
    }
    return out;
  });
}

async function setLook(page: Page, look: Look): Promise<void> {
  await page.evaluate(({ zoom, text }) => {
    const root = document.documentElement;
    root.style.setProperty("--app-zoom", String(zoom));
    root.style.fontSize = text === 1 ? "" : `${text * 100}%`;
  }, look);
}

/**
 * Every look judged: each width at each zoom, then larger text. Larger text
 * makes a panel as narrow as its width over the scale, so that is judged only
 * where it stays at or over the narrowest width.
 */
function looks(): { width: number; look: Look }[] {
  const out: { width: number; look: Look }[] = [];
  for (const zoom of ZOOMS)
    for (const width of WIDTHS) out.push({ width, look: { zoom, text: 1 } });
  for (const width of WIDTHS)
    if (width / TEXT_SCALE >= WIDTHS[0])
      out.push({ width, look: { zoom: 1, text: TEXT_SCALE } });
  return out;
}

const said = (width: number, look: Look): string =>
  `${width}px panel, zoom ${look.zoom}, text ${look.text * 100}%`;

/**
 * Mounts the finder alone, in `font` as the person's interface font when one
 * is given; returns its panel.
 */
async function mountFinder(
  page: Page,
  state: object,
  font: string | null = null,
): Promise<Locator> {
  await page.goto(KANBAN_URL, { waitUntil: "load" });
  if (font !== null)
    await page.evaluate((face) => {
      document.documentElement.style.setProperty("--ui-font-family", face);
    }, font);
  await page.addScriptTag({
    type: "module",
    content: `import { mountBoardFinder } from "/tests/e2e/mount/boardFinder.tsx"; mountBoardFinder(${JSON.stringify(state)});`,
  });
  const panel = page.getByTestId("finder-panel");
  try {
    await expect(panel.getByTestId("kanban-search")).toBeVisible({
      timeout: 30_000,
    });
  } catch (error) {
    console.error("finder mount failure", {
      state,
      observed: await page
        .evaluate(() => {
          const host = document.querySelector('[data-testid="finder-panel"]');
          return {
            url: location.href,
            ready: document.readyState,
            elapsed: performance.now(),
            host:
              host === null
                ? null
                : {
                    connected: host.isConnected,
                    children: host.childElementCount,
                    textLength: host.textContent?.length,
                    display: getComputedStyle(host).display,
                    visibility: getComputedStyle(host).visibility,
                  },
            noticesInstalled: typeof window.setFinderNotices === "function",
            scripts: [...document.scripts].map((script) => ({
              src: script.src,
              type: script.type,
            })),
          };
        })
        .catch(() => "page diagnostic unavailable"),
    });
    throw error;
  }
  await page.evaluate(() => document.fonts.ready);
  return panel;
}

/**
 * How wide the line's widest words are on one line in the panel's font, the
 * failures in bold as the line draws them. A wide-font case whose words fit
 * the line anyway proves nothing about words wider than it.
 */
async function widestLineWords(panel: Locator): Promise<number> {
  return panel.evaluate(
    (p, words) => {
      let widest = 0;
      for (const [said, bold] of words) {
        const probe = document.createElement("span");
        probe.className = `text-body whitespace-nowrap ${bold ? "font-bold" : ""}`;
        probe.style.position = "absolute";
        probe.textContent = said;
        p.append(probe);
        widest = Math.max(widest, probe.getBoundingClientRect().width);
        probe.remove();
      }
      return widest;
    },
    [
      [LINE.gettingReady, false],
      [LINE.meaningOff, false],
      [LINE.meaningFailed, true],
      [LINE.searchFailed, true],
    ] as [string, boolean][],
  );
}

/** The panel's content box: its edges less the board's side gutter. */
async function contentEdges(panel: Locator): Promise<[number, number]> {
  return panel.evaluate((p) => {
    const r = p.getBoundingClientRect();
    const s = getComputedStyle(p);
    return [
      r.left + Number.parseFloat(s.paddingLeft),
      r.right - Number.parseFloat(s.paddingRight),
    ] as [number, number];
  });
}

const NO_FILTER = {
  text: "",
  column: null,
  author: null,
  waiting: false,
  files: false,
  unreceived: false,
};

test.describe("the board's search, sort and filters in a narrow panel", () => {
  test("nothing is cut with every search mode offered, empty and with everything on", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const states = [
      {
        key: "empty",
        filter: NO_FILTER,
        sort: "newest",
        mode: "keyword",
        error: null,
      },
      {
        key: "everything-on",
        filter: {
          text: "pelican release checklist",
          column: "waiting-on-review",
          author: "orchestrator",
          waiting: true,
          files: true,
          unreceived: true,
        },
        sort: "best",
        mode: "mixed",
        // The longest a refusal says: its plain words, why, and the desktop's
        // own with one long name in them, opened.
        error: {
          said: "That meaning model can't be used. Check it under Settings › Models.",
          why: "The meaning model did not answer, or could not be used.",
          detail:
            "The board embedding model can't be used: models.embed_board_nomic_large does not resolve to an embedding route",
        },
        notice:
          "Search by meaning is off now, so the board searches by words. Turn it on in Settings › General › Board.",
      },
    ];
    const found: string[] = [];
    for (const font of FONTS)
      for (const state of states) {
        const panel = await mountFinder(
          page,
          { ...state, width: WIDTHS[0] },
          font,
        );
        const finder = panel.getByTestId("kanban-finder");
        await panel.getByTestId("kanban-filters-toggle").click();
        const dialog = page.getByRole("dialog", { name: "Sort and filter" });
        await expect(dialog.getByTestId("kanban-filter-column")).toBeVisible();
        await expect(dialog).toHaveAccessibleDescription(
          "Choose how to search, order and narrow the cards. Changes apply as you choose.",
        );
        // A portal belongs to the viewport, not the narrow panel behind it.
        // Its children must still fit its own box, measured at the same rest.
        await expect(dialog).toHaveCSS("opacity", "1");
        await expect(dialog).toHaveCSS("transform", "none");
        const dialogBox = await dialog.boundingBox();
        if (dialogBox === null) throw new Error("options dialog has no box");
        const viewport = page.viewportSize();
        if (viewport === null)
          throw new Error("options dialog needs a viewport");
        expect(dialogBox.x).toBeGreaterThanOrEqual(0);
        expect(dialogBox.y).toBeGreaterThanOrEqual(0);
        expect(dialogBox.x + dialogBox.width).toBeLessThanOrEqual(
          viewport.width,
        );
        expect(dialogBox.y + dialogBox.height).toBeLessThanOrEqual(
          viewport.height,
        );
        expect(
          await cuts(dialog, dialogBox.x, dialogBox.x + dialogBox.width),
        ).toEqual([]);
        await page.screenshot({
          path: testInfo.outputPath(
            `finder-options-${state.key}-${font === null ? "app" : "wide"}-${project}.png`,
          ),
        });
        await page.keyboard.press("Escape");
        await expect(dialog).toBeHidden();
        await expect(panel.getByTestId("kanban-filters-toggle")).toBeFocused();
        // A failed search says so on its line, the rest under Details.
        if (state.error !== null)
          await expect(panel.getByTestId("kanban-search-error")).toHaveText(
            LINE.searchFailed,
          );
        if (font !== null) {
          const [left, right] = await contentEdges(panel);
          expect(
            await widestLineWords(panel),
            "the wide font makes the line's words wider than the narrowest line",
          ).toBeGreaterThan(right - left);
        }
        for (const { width, look } of looks()) {
          await setLook(page, look);
          await panel.evaluate((p, w) => {
            p.style.width = `${w}px`;
          }, width);
          const [left, right] = await contentEdges(panel);
          for (const cut of [
            ...(await cuts(finder, left, right)),
            ...(await lineSpills(panel)),
          ])
            found.push(
              `${state.key}, ${fontSaid(font)}, ${said(width, look)}: ${cut}`,
            );
          if (
            look.zoom === 1 &&
            look.text === 1 &&
            [120, 240].includes(width)
          ) {
            const shot = `${state.key}-${font === null ? "" : "wide-"}${width}-${project}.png`;
            await panel.screenshot({
              path: testInfo.outputPath(`finder-narrow-${shot}`),
            });
            // The line lies below the panel's first screen when every
            // filter is on, so it is seen on its own too.
            const line = panel.getByTestId("kanban-search-line");
            if ((await line.count()) > 0)
              await line.screenshot({
                path: testInfo.outputPath(`finder-narrow-line-${shot}`),
              });
          }
        }
      }
    expect(found, "cut, hidden or past the panel").toEqual([]);
    expect(errors, "browser errors").toEqual([]);
  });

  for (const scheme of ["light", "dark"] as const)
    test(`meaning search getting ready is a quiet status on the line under the count, ${scheme}`, async ({
      page,
    }, testInfo) => {
      const project = testInfo.project.name;
      const errors = collectBrowserErrors(page);
      await page.emulateMedia({ colorScheme: scheme });
      const viewport = page.viewportSize()?.width ?? 1280;
      const READY =
        "Search by meaning is getting ready. Search by words until it is.";
      // The narrowest and a narrow board panel, and the whole width this
      // project's screen gives the board: a phone's at the phone project.
      // The narrowest again in a wide font, whose words need two lines.
      const cases: [number, string | null][] = [
        [WIDTHS[0], null],
        [WIDTHS[2], null],
        [viewport, null],
        [WIDTHS[0], WIDE_FONT],
      ];
      for (const [width, font] of cases) {
        const panel = await mountFinder(
          page,
          {
            width,
            filter: { ...NO_FILTER, text: "bird watching" },
            sort: "best",
            mode: "vector",
            error: null,
            gettingReady: READY,
          },
          font,
        );
        if (font !== null) {
          const [left, right] = await contentEdges(panel);
          expect(
            await widestLineWords(panel),
            "the wide font makes the line's words wider than the narrowest line",
          ).toBeGreaterThan(right - left);
        }
        // The finder stays usable without opening its options.
        const notice = panel.getByTestId("kanban-search-status");
        await expect(notice).toHaveText(LINE.gettingReady);
        await expect(notice).toHaveAttribute("role", "status");
        await expect(notice).not.toHaveAttribute("data-tone", /.*/);
        await expect(notice).toBeInViewport();
        await expect(panel.getByRole("alert")).toHaveCount(0);
        // Neither the error colour nor bold: a passing state.
        const look = await notice.evaluate((n) => {
          const probe = document.createElement("span");
          probe.className = "text-destructive";
          n.parentElement?.append(probe);
          const bad = getComputedStyle(probe).color;
          probe.remove();
          const s = getComputedStyle(n);
          return { color: s.color, bad, weight: Number(s.fontWeight) };
        });
        expect(look.color).not.toBe(look.bad);
        expect(look.weight).toBeLessThan(600);
        // In the finder's flow, under the search's options and the count,
        // before what follows.
        const said = await notice.boundingBox();
        const options = await panel
          .getByTestId("kanban-filters-toggle")
          .boundingBox();
        const count = await panel.getByTestId("kanban-shown").boundingBox();
        const line = await panel
          .getByTestId("kanban-search-line")
          .boundingBox();
        const card = await panel.getByTestId("finder-follower").boundingBox();
        if (
          said === null ||
          options === null ||
          count === null ||
          line === null ||
          card === null
        )
          throw new Error("the line, the options or the count are not drawn");
        expect(said.y).toBeGreaterThanOrEqual(options.y + options.height - 0.5);
        expect(line.y).toBeGreaterThanOrEqual(count.y + count.height - 0.5);
        expect(card.y, "the card below is clear of the line").toBeGreaterThan(
          line.y + line.height - 0.5,
        );
        const [left, right] = await contentEdges(panel);
        expect([
          ...(await cuts(panel.getByTestId("kanban-finder"), left, right)),
          ...(await lineSpills(panel)),
        ]).toEqual([]);
        if (width === WIDTHS[0])
          await panel.screenshot({
            path: testInfo.outputPath(
              `finder-getting-ready-${font === null ? "" : "wide-"}${width}-${scheme}-${project}.png`,
            ),
          });
        // Mounted alone over the live board, which is not what is judged:
        // hidden, so axe does not give up on contrast where the two overlap.
        await page.evaluate(() => {
          for (const el of document.body.children)
            if (
              el instanceof HTMLElement &&
              el.getAttribute("data-testid") !== "finder-panel"
            )
              el.style.display = "none";
        });
        // At the narrowest panel the box's own clear mark lies over the box,
        // which axe cannot see past, whatever the line does.
        if (width !== WIDTHS[0])
          await judgePage(
            page,
            testInfo,
            `finder-getting-ready-${width}-${scheme}-${project}`,
            '[data-testid="finder-panel"]',
          );
      }
      expect(errors, "browser errors").toEqual([]);
    });

  test("no control and no card moves when meaning search's news comes or goes", async ({
    page,
  }, testInfo) => {
    // Eight mounts, each walked through every notice and a retyping.
    test.setTimeout(160_000);
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const viewport = page.viewportSize()?.width ?? 1280;
    const READY =
      "Search by meaning is getting ready. Search by words until it is.";
    const FAILED = {
      said: "Search by meaning could not get ready. Try again, or search by words.",
      why: "Hylla is not allowed to change the board's file.",
      detail:
        "Storage backend error: sqlite backend error: attempt to write a readonly database",
    };
    /** Where every control the pointer can be on sits now. */
    const places = async (panel: Locator) => {
      const out: Record<string, number[]> = {};
      for (const id of [
        "kanban-search",
        "kanban-search-close",
        "kanban-filters-toggle",
        "kanban-search-mode",
        "kanban-sort",
        "kanban-filter-column",
        "kanban-filter-waiting",
        "kanban-filters-clear",
        "kanban-shown",
        "kanban-search-line",
      ]) {
        const at = panel.getByTestId(id);
        if ((await at.count()) === 0) continue;
        const box = await at.boundingBox();
        if (box !== null)
          out[id] = [box.x, box.y, box.width, box.height].map((n) =>
            Math.round(n),
          );
      }
      return out;
    };
    // The narrowest panel, a narrow one, and the whole width; and the
    // narrowest in a wide font, whose words need two lines.
    const cases: [number, string | null][] = [
      [WIDTHS[0], null],
      [WIDTHS[2], null],
      [viewport, null],
      [WIDTHS[0], WIDE_FONT],
    ];
    for (const [width, font] of cases)
      for (const folded of [true, false]) {
        // No notice at first: where the card sits then is where it sits
        // with nothing to say, so any gap a notice leaves shows against it.
        const panel = await mountFinder(
          page,
          {
            width,
            filter: { ...NO_FILTER, text: "bird watching", waiting: true },
            sort: "best",
            mode: "vector",
            error: null,
          },
          font,
        );
        const at = `${width}px, ${fontSaid(font)}`;
        if (font !== null) {
          const [left, right] = await contentEdges(panel);
          expect(
            await widestLineWords(panel),
            "the wide font makes the line's words wider than the narrowest line",
          ).toBeGreaterThan(right - left);
        }
        if (!folded) {
          await panel.getByTestId("kanban-filters-toggle").click();
          await expect(
            page.getByRole("dialog", { name: "Sort and filter" }),
          ).toBeVisible();
          await page.keyboard.press("Escape");
          await expect(
            page.getByRole("dialog", { name: "Sort and filter" }),
          ).toBeHidden();
        }
        const set = (next: object) =>
          page.evaluate((n) => window.setFinderNotices?.(n), next);
        /** Where the card below the finder sits now. */
        const card = async () => {
          const box = await panel.getByTestId("finder-follower").boundingBox();
          if (box === null) throw new Error("the card below is not drawn");
          return Math.round(box.y);
        };
        const before = await places(panel);
        expect(Object.keys(before).length).toBeGreaterThan(3);
        const below = await card();
        /** Every control and the card below are where they were. */
        const still = async (step: string) => {
          expect(await places(panel), `${step}, ${at}`).toEqual(before);
          expect(await card(), `the card below, ${step}, ${at}`).toBe(below);
        };
        /** The line's words whole, and nothing over the card below. */
        const whole = async (step: string) => {
          expect(await lineSpills(panel), `${step}, ${at}`).toEqual([]);
          const covered = await panel
            .getByTestId("finder-follower")
            .evaluate((c) => {
              const r = c.getBoundingClientRect();
              const at = document.elementFromPoint(
                r.left + r.width / 2,
                r.top + r.height / 2,
              );
              return at === null || c.contains(at)
                ? null
                : at.outerHTML.slice(0, 80);
            });
          expect(covered, `${step}: the card below is covered`).toBeNull();
        };
        // Getting ready, then ready.
        await set({ gettingReady: READY, meaningFailed: null });
        await expect(panel.getByTestId("kanban-search-status")).toHaveText(
          LINE.gettingReady,
        );
        await still("getting ready");
        await whole("getting ready");
        await set({ gettingReady: null, meaningFailed: null });
        await expect(panel.getByTestId("kanban-search-status")).toHaveText("");
        await still("ready");
        // Could not get ready, then trying again, then ready.
        await set({ gettingReady: null, meaningFailed: FAILED });
        await expect(
          panel.getByTestId("kanban-search-meaning-failed"),
        ).toHaveText(LINE.meaningFailed);
        await still("failed");
        await whole("failed");
        if (!folded && [WIDTHS[0], viewport].includes(width))
          await panel.screenshot({
            path: testInfo.outputPath(
              `finder-no-jump-${font === null ? "" : "wide-"}${width}-${project}.png`,
            ),
          });
        await set({ gettingReady: READY, meaningFailed: null });
        await still("trying again");
        await set({ gettingReady: null, meaningFailed: null });
        await still("ready again");
        // A search that failed, and its going.
        await set({ gettingReady: null, meaningFailed: null, error: FAILED });
        await expect(panel.getByTestId("kanban-search-error")).toHaveText(
          LINE.searchFailed,
        );
        await still("search failed");
        await whole("search failed");
        await set({ gettingReady: null, meaningFailed: null });
        await still("search failure gone");
        // The words emptied and typed again: nothing held from before
        // comes back as a gap, and nothing the line says moves the card.
        const field = panel.getByTestId("kanban-search");
        // Emptied, the sort offers no "Best match" and its own words change,
        // which is the sort's doing: judged once the words are back.
        await field.fill("");
        await field.pressSequentially("bird watching");
        await still("typed again");
        await set({ gettingReady: null, meaningFailed: FAILED });
        await still("failed after typing again");
        // The caret is already at the end; End would scroll the panel.
        await field.press("Backspace");
        await still("a key after failing");
        await field.press("g");
        await set({ gettingReady: null, meaningFailed: null });
        await still("cleared after typing again");
      }
    expect(errors, "browser errors").toEqual([]);
  });

  test("the count keeps its height while a search is on its way", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const viewport = page.viewportSize()?.width ?? 1280;
    const found: string[] = [];
    const hidden: string[] = [];
    for (const width of [...WIDTHS, viewport]) {
      const panel = await mountFinder(page, {
        width,
        filter: { ...NO_FILTER, text: "bird watching" },
        sort: "best",
        mode: "vector",
        error: null,
      });
      const count = panel.getByTestId("kanban-shown");
      const where = async () => {
        const c = await count.boundingBox();
        const card = await panel.getByTestId("finder-follower").boundingBox();
        if (c === null || card === null)
          throw new Error("the count or the card below is not drawn");
        return { height: Math.round(c.height), card: Math.round(card.y) };
      };
      const set = (searching: boolean) =>
        page.evaluate(
          (s) =>
            window.setFinderNotices?.({
              gettingReady: null,
              meaningFailed: null,
              searching: s,
            }),
          searching,
        );
      const idle = await where();
      await set(true);
      await expect(count).toHaveText("3 of 300 cards. Searching more…");
      await expect(count).toHaveAttribute("aria-busy", "true");
      const busy = await where();
      if (width === WIDTHS[2])
        await panel.screenshot({
          path: testInfo.outputPath(`finder-count-searching-${project}.png`),
        });
      await set(false);
      await expect(count).toHaveText("3 of 300 cards");
      const after = await where();
      if (busy.height !== idle.height || busy.card !== idle.card)
        found.push(
          `${width}px: searching ${JSON.stringify(busy)}, idle ${JSON.stringify(idle)}`,
        );
      if (after.height !== idle.height || after.card !== idle.card)
        found.push(
          `${width}px: done ${JSON.stringify(after)}, idle ${JSON.stringify(idle)}`,
        );
      // Told once, whole: the forms kept for size are never read out.
      hidden.push(
        await count.evaluate((p) =>
          [...(p.parentElement?.querySelectorAll("[data-count-form]") ?? [])]
            .map((f) => f.getAttribute("aria-hidden"))
            .join(),
        ),
      );
    }
    expect(found, "the count or the card below moved").toEqual([]);
    expect(hidden, "the forms kept for size are hidden from readers").toEqual(
      hidden.map(() => "true,true"),
    );
    expect(errors, "browser errors").toEqual([]);
  });

  for (const scheme of ["light", "dark"] as const)
    test(`meaning search that could not get ready says why and offers Try again, ${scheme}`, async ({
      page,
    }, testInfo) => {
      const project = testInfo.project.name;
      const errors = collectBrowserErrors(page);
      await page.emulateMedia({ colorScheme: scheme });
      const viewport = page.viewportSize()?.width ?? 1280;
      const FAILED = {
        said: "Search by meaning could not get ready. Try again, or search by words.",
        why: "Hylla is not allowed to change the board's file.",
        detail:
          "Storage backend error: sqlite backend error: attempt to write a readonly database",
      };
      for (const width of [WIDTHS[0], WIDTHS[2], viewport]) {
        const panel = await mountFinder(page, {
          width,
          filter: { ...NO_FILTER, text: "bird watching" },
          sort: "best",
          mode: "vector",
          error: null,
          meaningFailed: FAILED,
        });
        await page.evaluate(() => {
          window.finderRetries = 0;
        });
        const alert = panel.getByTestId("kanban-search-meaning-failed");
        await expect(alert).toHaveAttribute("role", "alert");
        await expect(alert).toHaveAttribute("data-tone", "error");
        await expect(alert).toHaveText(LINE.meaningFailed);
        const [left, right] = await contentEdges(panel);
        expect([
          ...(await cuts(panel.getByTestId("kanban-finder"), left, right)),
          ...(await lineSpills(panel)),
        ]).toEqual([]);
        // The words fail AA nowhere: bold body text on the page's own colour.
        await page.evaluate(() => {
          for (const el of document.body.children)
            if (
              el instanceof HTMLElement &&
              el.getAttribute("data-testid") !== "finder-panel"
            )
              el.style.display = "none";
        });
        await panel.screenshot({
          path: testInfo.outputPath(
            `finder-meaning-failed-${width}-${scheme}-${project}.png`,
          ),
        });
        // Judged where the getting-ready status is: at the narrowest panel
        // the box's own clear mark lies over the box, which axe cannot see
        // past, whatever this alert does.
        if (width !== WIDTHS[0])
          await judgePage(
            page,
            testInfo,
            `finder-meaning-failed-${width}-${scheme}-${project}`,
            '[data-testid="finder-panel"]',
          );

        // Details, by keyboard: the rest, in a dialog.
        const details = panel.getByRole("button", { name: "Details" });
        const target = await details.boundingBox();
        const box = await panel.getByTestId("kanban-search").boundingBox();
        if (target === null || box === null)
          throw new Error("Details or the box is not drawn");
        // A full touch target, as tall as the search box.
        expect(target.height).toBeGreaterThanOrEqual(box.height - 0.5);
        await details.focus();
        await page.keyboard.press("Enter");
        const dialog = page.getByRole("dialog");
        await expect(dialog).toBeVisible();
        await expect(dialog).toContainText(FAILED.said);
        // Its opening drawn to the end, so what is judged is the dialog at
        // rest, not mid-zoom over its overlay.
        await page.evaluate(() =>
          Promise.all(document.getAnimations().map((a) => a.finished)),
        );
        // Why in plain words; the storage's own words only on asking.
        await expect(
          dialog.getByTestId("kanban-search-details-why"),
        ).toHaveText(`Why: ${FAILED.why}`);
        const raw = dialog.getByText(FAILED.detail);
        await expect(raw).toBeHidden();
        await dialog.getByRole("button", { name: "Show more" }).click();
        await expect(raw).toBeVisible();
        await page.screenshot({
          path: testInfo.outputPath(
            `finder-meaning-details-${width}-${scheme}-${project}.png`,
          ),
        });
        // The mounted panel is fixed at its own layer, which on a phone's
        // width runs under the dialog where the board would not: hidden for
        // the scan, so axe judges the dialog over its overlay alone.
        if (width !== WIDTHS[0]) {
          await panel.evaluate((p) => {
            p.style.visibility = "hidden";
          });
          await judgePage(
            page,
            testInfo,
            `finder-meaning-details-${width}-${scheme}-${project}`,
            '[role="dialog"]',
          );
          await panel.evaluate((p) => {
            p.style.visibility = "";
          });
        }
        // Escape gives focus back to Details.
        await page.keyboard.press("Escape");
        await expect(dialog).toBeHidden();
        await expect(details).toBeFocused();
        // Try again, by keyboard, from the dialog: asked once, and it
        // closes.
        await page.keyboard.press("Enter");
        await expect(dialog).toBeVisible();
        const retry = dialog.getByRole("button", { name: "Try again" });
        await retry.focus();
        await page.keyboard.press("Enter");
        expect(await page.evaluate(() => window.finderRetries)).toBe(1);
        await expect(dialog).toBeHidden();
        // The failure still stands in this mount, so Details is still there
        // to take focus back.
        await expect(details).toBeFocused();
      }
      expect(errors, "browser errors").toEqual([]);
    });

  test("the live board's finder is whole at every narrow width", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const height = page.viewportSize()?.height ?? 800;
    await page.setViewportSize({ width: WIDTHS[0], height });
    await page.goto(KANBAN_URL);
    // Opened from its magnifier, in the board's one header row (DL-557).
    const open = page.getByTestId("kanban-search-open");
    await expect(open).toBeVisible({ timeout: 30_000 });
    await open.click();
    const finder = page.getByTestId("kanban-finder");
    await expect(finder).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
    const found: string[] = [];
    for (const { width, look } of looks()) {
      await page.setViewportSize({ width, height });
      await setLook(page, look);
      // The board's side gutter is the header row's own padding.
      const [left, right] = await page
        .locator("[data-board-header]")
        .evaluate((bar) => {
          const s = getComputedStyle(bar);
          const r = bar.getBoundingClientRect();
          return [
            Math.max(0, r.left) + Number.parseFloat(s.paddingLeft),
            Math.min(window.innerWidth, r.right) -
              Number.parseFloat(s.paddingRight),
          ] as [number, number];
        });
      for (const cut of await cuts(finder, left, right))
        found.push(`${said(width, look)}: ${cut}`);
      if (look.zoom === 1 && look.text === 1 && width === 120)
        await page.screenshot({
          path: testInfo.outputPath(
            `finder-narrow-live-${width}-${project}.png`,
          ),
        });
    }
    expect(found, "cut, hidden or past the panel").toEqual([]);
    expect(errors, "browser errors").toEqual([]);
  });
});
