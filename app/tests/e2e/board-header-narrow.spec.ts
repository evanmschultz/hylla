import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";

/**
 * The board's header is one line at every panel width, and the board's name
 * on it shows whole (developer: "Then header should always be just a single
 * line no matter the device."). Where the header has room, the layout choice
 * is the two-part "Board | Flow" group; in a narrower panel it is one small
 * button named "Layout", and New card and Columns show only their icons.
 *
 * The panel is the page here: `kanban.html` lays the board out in a
 * container as wide as the window, as a sidebar or a board tab does in the
 * app. 220 px is the narrowest sidebar (`SIDEBAR_MIN_WIDTH`); a phone is 320
 * to 375 px wide; a board tab in a wide window runs to 480 and past it.
 */

const KANBAN_URL = "/kanban.html";

/**
 * How the app frames the board: alone, as here, or in its sidebar, where the
 * header also holds the app's own Expand button (`?frame=sidebar`, read by
 * the standalone route), which the width steps must leave room for.
 */
const FRAMES = [
  { name: "alone", query: "", fullFrom: 480 },
  // The sidebar is at most 480 px wide: beside Expand the group never has
  // room there, so the layout choice is always one button.
  {
    name: "in the sidebar, with Expand",
    query: "?frame=sidebar",
    fullFrom: Number.POSITIVE_INFINITY,
  },
] as const;

/** Panel widths in CSS px, widest first, each judged. */
const JUDGED = [480, 375, 320, 274, 220] as const;

/** Widths only measured and reported, not judged: just under the switch,
 * past the narrowest sidebar, and a wide tab. */
const MEASURED = [479, 160, 1024] as const;

for (const frame of FRAMES)
  test(`the board's header is one line and its title whole at every panel width, ${frame.name}`, async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const height = page.viewportSize()?.height ?? 800;
    await page.goto(`${KANBAN_URL}${frame.query}`);
    // The header holds every control once the board is read.
    await expect(page.getByTestId("kanban-columns-open")).toBeVisible({
      timeout: 30_000,
    });
    // The frame's own button is in the row it measures, or the case proves
    // nothing.
    if (frame.query !== "")
      await expect(
        page.getByRole("button", { name: "Expand board" }),
      ).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
    const found: string[] = [];
    const seen: string[] = [];
    for (const width of [...JUDGED, ...MEASURED]) {
      await page.setViewportSize({ width, height });
      const look = await page.locator("[data-board-header]").evaluate((bar) => {
        const SLACK = 0.5;
        const out: string[] = [];
        const row = bar.querySelector("[data-board-header-row]");
        const title = bar.querySelector("[data-panel-title]");
        if (!(row instanceof HTMLElement) || !(title instanceof HTMLElement))
          return { out: ["no header row or title"], said: "", full: false };
        const t = title.getBoundingClientRect();
        // The title's whole word: drawn, and no wider than its own box.
        if (t.width < 1) out.push(`title is ${t.width}px wide`);
        if (title.scrollWidth > title.clientWidth + SLACK)
          out.push(
            `title needs ${title.scrollWidth}px and has ${title.clientWidth}px`,
          );
        const s = getComputedStyle(bar);
        const b = bar.getBoundingClientRect();
        const lo = b.left + Number.parseFloat(s.paddingLeft);
        const hi = b.right - Number.parseFloat(s.paddingRight);
        // Each control once: a group counts as one, not as its items.
        const controls = [
          ...bar.querySelectorAll('button, [role="radiogroup"]'),
        ].filter(
          (c) =>
            c.getBoundingClientRect().width > 0 &&
            c.parentElement?.closest('[role="radiogroup"]') == null,
        );
        const name = (c: Element) =>
          c.getAttribute("aria-label") ??
          c.getAttribute("data-testid") ??
          (c.textContent ?? "").trim();
        const boxes = [
          { name: "title", r: t },
          ...controls.map((c) => ({
            name: name(c),
            r: c.getBoundingClientRect(),
          })),
        ];
        for (const [i, a] of boxes.entries()) {
          if (a.r.left < lo - SLACK || a.r.right > hi + SLACK)
            out.push(
              `${a.name} spans ${Math.round(a.r.left)}..${Math.round(a.r.right)}, header ${Math.round(lo)}..${Math.round(hi)}`,
            );
          for (const z of boxes.slice(i + 1)) {
            const over =
              a.r.left < z.r.right - SLACK &&
              a.r.right > z.r.left + SLACK &&
              a.r.top < z.r.bottom - SLACK &&
              a.r.bottom > z.r.top + SLACK;
            if (over) out.push(`${a.name} and ${z.name} overlap`);
          }
        }
        // One line: the row is as tall as its tallest control or its own
        // least height, and every control sits beside the title, none below.
        const r = row.getBoundingClientRect();
        const line = Math.max(
          Number.parseFloat(getComputedStyle(row).minHeight) || 0,
          ...boxes.map((x) => x.r.height),
        );
        if (r.height > line + SLACK)
          out.push(`the row is ${r.height}px tall, one line is ${line}px`);
        for (const x of boxes)
          if (x.r.top >= t.bottom - SLACK || x.r.bottom <= t.top + SLACK)
            out.push(`${x.name} is on another line than the title`);
        const group = bar.querySelector('[data-testid="kanban-layout"]');
        const full =
          group instanceof HTMLElement &&
          group.getBoundingClientRect().width > 0;
        const widths = boxes
          .map((x) => `${x.name} ${Math.round(x.r.width)}`)
          .join(", ");
        return {
          out,
          full,
          said: `row ${Math.round(r.width)}x${Math.round(r.height)}, room ${Math.round(hi - lo)}, title ${title.clientWidth}/${title.scrollWidth}; ${widths}`,
        };
      });
      const at = `${width}px panel`;
      seen.push(`${at}: ${look.said}`);
      if (!(JUDGED as readonly number[]).includes(width)) {
        if (look.out.length > 0)
          seen.push(`${at} (not judged): ${look.out.join("; ")}`);
        continue;
      }
      for (const f of look.out) found.push(`${at}: ${f}`);
      const full = width >= frame.fullFrom;
      if (look.full !== full)
        found.push(
          `${at}: the layout choice is ${look.full ? "the group" : "one button"}`,
        );
      await expect(
        page.getByRole(full ? "radiogroup" : "button", { name: "Layout" }),
        at,
      ).toBeVisible();
      await page.screenshot({
        path: testInfo.outputPath(`board-header-${frame.name}-${width}.png`),
      });
    }
    testInfo.annotations.push({ type: "widths", description: seen.join("; ") });
    console.log(seen.join("\n"));
    expect(
      found,
      "the header past one line, the title cut, or a control over another",
    ).toEqual([]);
    expect(errors, "browser errors").toEqual([]);
  });
