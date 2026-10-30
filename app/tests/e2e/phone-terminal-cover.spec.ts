import type { Page, TestInfo } from "@playwright/test";
import { assertClean, colourAlpha, scan } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { picture } from "./picture";
import { expect, test } from "./strict-page";
import { installTauriStub } from "./tauri-stub";

/**
 * DL-526, in a real engine: a phone terminal's history is read with the rows
 * in view. While a finger drags, or while the view is back in the history,
 * the "has control" and "Not live" covers drop their blur and wash and keep
 * their words as a small bar along the top. At the live bottom the whole
 * cover is back.
 *
 * The phone build's page needs a paired desktop to hold a terminal at all, so
 * a real xterm, the real covers and the phone's drag handler are mounted on a
 * page Vite serves (`mount/terminalCover.tsx`).
 */

function phoneOnly(info: TestInfo): void {
  test.skip(
    !info.project.name.endsWith("375x667"),
    "a phone-sized page only; the engine is what matters",
  );
}

async function mount(
  page: Page,
  cover: "owner" | "not-live",
  cut = false,
): Promise<void> {
  await installTauriStub(page);
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content: `import { mountTerminalCover } from "/tests/e2e/mount/terminalCover.tsx"; mountTerminalCover(${JSON.stringify(cover)}, ${JSON.stringify(cut)});`,
  });
  await page.waitForFunction(() => "__term" in window, undefined, {
    timeout: 30_000,
  });
  await page.evaluate(() => document.fonts.ready);
}

type Look = {
  reading: string | null;
  backdrop: string;
  background: string;
  /** The bar's box against the surface's, when the cover is a bar. */
  bar: { top: number; height: number; surface: number } | null;
  text: string;
  /** What stands over the grid below the bar, painted or blurred. */
  over: string[];
};

/** How a cover is drawn, and what of it stands between the reader and a row. */
function look(page: Page, testId: string): Promise<Look> {
  return page.evaluate((id) => {
    const cover = document.querySelector(`[data-testid="${id}"]`);
    const surface = document.querySelector('[data-testid="cover-surface"]');
    if (!(cover instanceof HTMLElement) || surface === null)
      throw new Error(`no ${id} over the grid`);
    const style = getComputedStyle(cover) as CSSStyleDeclaration & {
      webkitBackdropFilter?: string;
    };
    const backdrop =
      style.backdropFilter && style.backdropFilter !== ""
        ? style.backdropFilter
        : (style.webkitBackdropFilter ?? "none");
    const s = surface.getBoundingClientRect();
    const barEl = cover.querySelector('[data-testid="terminal-cover-bar"]');
    const b = barEl?.getBoundingClientRect() ?? null;
    // A point on the grid well below wherever the bar ends.
    const y = (b ? b.bottom : s.top) + 60;
    const over: string[] = [];
    for (const el of document.elementsFromPoint(s.left + s.width / 2, y)) {
      if (el.closest(".xterm") !== null) break;
      const cs = getComputedStyle(el) as CSSStyleDeclaration & {
        webkitBackdropFilter?: string;
      };
      const blur = cs.backdropFilter || cs.webkitBackdropFilter || "none";
      if (blur !== "none") over.push(`${el.tagName} blur ${blur}`);
      over.push(`${el.tagName} bg ${cs.backgroundColor}`);
    }
    return {
      reading: cover.getAttribute("data-reading"),
      backdrop,
      background: style.backgroundColor,
      bar: b
        ? { top: b.top - s.top, height: b.height, surface: s.height }
        : null,
      text: cover.textContent ?? "",
      over,
    };
  }, testId);
}

/** What stands over the grid that hides it: a blur, or paint that is not clear. */
function hiding(over: string[]): string[] {
  return over.filter((entry) => {
    if (entry.includes(" blur ")) return true;
    const colour = entry.slice(entry.indexOf(" bg ") + 4);
    return colourAlpha(colour) > 0;
  });
}

/**
 * Touches as a finger sends them, landing on the cover, each `t` ms into the
 * gesture so the drag is slow and leaves no glide behind it.
 */
function touch(
  page: Page,
  testId: string,
  type: "touchstart" | "touchmove" | "touchend",
  y: number,
  t: number,
): Promise<void> {
  return page.evaluate(
    ({ id, type, y, t }) => {
      const cover = document.querySelector(`[data-testid="${id}"]`);
      if (cover === null) throw new Error(`no ${id}`);
      const box = cover.getBoundingClientRect();
      const at = { clientX: box.left + 60, clientY: box.top + y };
      const e = new Event(type, { bubbles: true, cancelable: true });
      Object.defineProperty(e, "touches", {
        value: type === "touchend" ? [] : [at],
      });
      Object.defineProperty(e, "changedTouches", { value: [at] });
      Object.defineProperty(e, "timeStamp", { value: t });
      cover.dispatchEvent(e);
    },
    { id: testId, type, y, t },
  );
}

function viewport(page: Page): Promise<{ y: number; base: number }> {
  return page.evaluate(() => {
    type Term = { buffer: { active: { viewportY: number; baseY: number } } };
    const b = (window as unknown as { __term: Term }).__term.buffer.active;
    return { y: b.viewportY, base: b.baseY };
  });
}

/**
 * Starts recording every node or text the cover's live region gains, loses or
 * rewrites. A screen reader announces those, and only those: a class or an
 * attribute changing is silent.
 */
function watchWords(page: Page, testId: string): Promise<void> {
  return page.evaluate((id) => {
    const cover = document.querySelector(`[data-testid="${id}"]`);
    if (cover === null) throw new Error(`no ${id}`);
    const seen: string[] = [];
    (window as unknown as { __words: string[] }).__words = seen;
    new MutationObserver((records) => {
      for (const r of records) {
        const what = (n: Node) => n.textContent ?? n.nodeName;
        for (const n of r.addedNodes) seen.push(`added ${what(n)}`);
        for (const n of r.removedNodes) seen.push(`removed ${what(n)}`);
        if (r.type === "characterData") seen.push(`text ${what(r.target)}`);
      }
    }).observe(cover, { childList: true, characterData: true, subtree: true });
  }, testId);
}

function wordsChanged(page: Page): Promise<string[]> {
  return page.evaluate(
    () => (window as unknown as { __words: string[] }).__words,
  );
}

function expectWhole(seen: Look, label: string): void {
  expect(seen.reading, label).toBe("false");
  expect(seen.backdrop, `${label}: blurred`).not.toBe("none");
  expect(colourAlpha(seen.background), `${label}: washed`).toBeGreaterThan(0);
  expect(seen.bar, `${label}: no bar`).toBeNull();
}

function expectBar(seen: Look, label: string): void {
  expect(seen.reading, label).toBe("true");
  expect(seen.backdrop, `${label}: blur`).toBe("none");
  expect(colourAlpha(seen.background), `${label}: wash`).toBe(0);
  if (seen.bar === null) throw new Error(`${label}: no bar`);
  expect(seen.bar.top, `${label}: bar at the top`).toBeLessThanOrEqual(1);
  expect(seen.bar.height, `${label}: a small bar`).toBeLessThan(
    seen.bar.surface / 4,
  );
  expect(hiding(seen.over), `${label}: the rows are hidden by`).toEqual([]);
}

test.describe("a phone terminal's history under a cover", () => {
  test("the has-control cover gives way while a finger drags and while the view is back", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page, "owner");
    const id = "terminal-owner-blur";
    await expect(page.getByTestId(id)).toBeVisible();

    const rest = await look(page, id);
    expectWhole(rest, "at rest");
    expect(rest.text).toContain("iPhone has control.");
    // A finger drives this grid: it is told to tap, never to click.
    expect(rest.text).toContain("Tap to take control.");
    expect(rest.text).not.toContain("Click");
    await picture(page, info, "cover-owner-rest");
    await watchWords(page, id);

    // A finger down and dragging, not yet lifted.
    await touch(page, id, "touchstart", 200, 0);
    await touch(page, id, "touchmove", 240, 400);
    await touch(page, id, "touchmove", 320, 800);
    await expect(page.getByTestId(id)).toHaveAttribute("data-reading", "true");
    const dragging = await look(page, id);
    expectBar(dragging, "dragging");
    expect(dragging.text).toContain("iPhone has control.");
    expect(dragging.text).toContain("Tap to take control.");
    await picture(page, info, "cover-owner-dragging");

    // Lifted, and back in the history: still a bar.
    await touch(page, id, "touchend", 320, 800);
    const at = await viewport(page);
    expect(at.y, "the view moved back").toBeLessThan(at.base);
    const back = await look(page, id);
    expectBar(back, "back in the history");
    assertClean(
      await scan(page, `[data-testid="${id}"]`),
      "the has-control bar",
    );
    await picture(page, info, "cover-owner-back");

    // The bar still takes control, as the whole cover does.
    await page.getByTestId("terminal-cover-bar").click();
    await expect
      .poll(() =>
        page.evaluate(
          () => (window as unknown as { __takes?: number }).__takes,
        ),
      )
      .toBe(1);

    // At the live bottom the whole cover returns.
    await page.evaluate(() =>
      (
        window as unknown as { __term: { scrollToBottom(): void } }
      ).__term.scrollToBottom(),
    );
    await expect(page.getByTestId(id)).toHaveAttribute("data-reading", "false");
    expectWhole(await look(page, id), "at the bottom again");
    await picture(page, info, "cover-owner-bottom");
    // Nothing about who has control changed, so nothing was said again.
    expect(
      await wordsChanged(page),
      "words put back into the live region",
    ).toEqual([]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * Seen on a simulator: at the top of a cut history the "has control" bar was
   * drawn over "Older output is on the computer", so neither could be read.
   */
  test("the bar sits below the note at the top of a cut history, never over it", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page, "owner", true);
    const id = "terminal-owner-blur";
    await expect(page.getByTestId(id)).toBeVisible();

    await page.evaluate(() =>
      (
        window as unknown as { __term: { scrollToTop(): void } }
      ).__term.scrollToTop(),
    );
    const note = page.getByTestId("history-top-note");
    await expect(note).toBeVisible();
    await expect(page.getByTestId(id)).toHaveAttribute("data-reading", "true");

    /** The note's and the bar's boxes, and what is drawn at each centre. */
    const boxes = () =>
      page.evaluate(() => {
        const n = document.querySelector('[data-testid="history-top-note"]');
        const b = document.querySelector('[data-testid="terminal-cover-bar"]');
        const s = document.querySelector('[data-testid="cover-surface"]');
        if (!n || !b || !s) throw new Error("not drawn");
        const nr = n.getBoundingClientRect();
        const br = b.getBoundingClientRect();
        const sr = s.getBoundingClientRect();
        const atNote = document.elementFromPoint(
          nr.left + nr.width / 2,
          Math.max(sr.top, nr.top) + 4,
        );
        const atBar = document.elementFromPoint(
          br.left + br.width / 2,
          br.top + br.height / 2,
        );
        return {
          note: { top: nr.top - sr.top, bottom: nr.bottom - sr.top },
          bar: { top: br.top - sr.top, bottom: br.bottom - sr.top },
          noteOnTop:
            atNote?.closest('[data-testid="history-top-note"]') !== null,
          barOnTop:
            atBar?.closest('[data-testid="terminal-cover-bar"]') !== null,
        };
      });
    const scrollView = (top: number) =>
      page.evaluate((y) => {
        const v = document.querySelector('[data-testid="cover-view"]');
        if (!(v instanceof HTMLElement)) throw new Error("no view");
        v.scrollTop = y;
        return v.scrollTop;
      }, top);

    const whole = await boxes();
    expect(whole.note.top, "the note at the view's top").toBeGreaterThanOrEqual(
      -0.5,
    );
    expect(whole.bar.top, "the bar below the note").toBeGreaterThanOrEqual(
      whole.note.bottom - 0.5,
    );
    expect(whole.noteOnTop, "nothing drawn over the note").toBe(true);
    expect(whole.barOnTop, "nothing drawn over the bar").toBe(true);
    assertClean(
      await scan(page, `[data-testid="${id}"]`),
      "the bar under the note",
    );
    await picture(page, info, "cover-owner-cut-top");

    // The note scrolls with the rows; the bar follows its edge.
    const moved = await scrollView(20);
    expect(moved).toBe(20);
    await expect
      .poll(async () => {
        const b = await boxes();
        return Math.abs(b.bar.top - b.note.bottom);
      })
      .toBeLessThanOrEqual(1);
    expect((await boxes()).noteOnTop).toBe(true);

    // Scrolled past the note, the bar is back at the view's top.
    await scrollView(10_000);
    await expect
      .poll(async () => (await boxes()).bar.top)
      .toBeLessThanOrEqual(1);
    await picture(page, info, "cover-owner-cut-scrolled");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("the Not live cover gives way while the view is back, keeping its way out", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const errors = collectBrowserErrors(page);
    await mount(page, "not-live");
    const id = "mirror-not-live";
    await expect(page.getByTestId(id)).toBeVisible();
    expectWhole(await look(page, id), "at rest");
    await picture(page, info, "cover-notlive-rest");
    await watchWords(page, id);

    await page.evaluate(() =>
      (
        window as unknown as { __term: { scrollLines(n: number): void } }
      ).__term.scrollLines(-30),
    );
    await expect(page.getByTestId(id)).toHaveAttribute("data-reading", "true");
    const back = await look(page, id);
    expectBar(back, "back in the history");
    expect(back.text).toContain("Not live.");
    expect(back.text).toContain("This is the last screen from");
    expect(back.text).toContain("Typing waits until it is back.");

    // The way back stays, whole and a finger's size, inside the bar.
    const reconnect = page.getByRole("button", { name: "Reconnect" });
    await expect(reconnect).toBeVisible();
    const box = await reconnect.boundingBox();
    const bar = await page.getByTestId("terminal-cover-bar").boundingBox();
    if (box === null || bar === null) throw new Error("not laid out");
    expect(box.height).toBeGreaterThanOrEqual(32);
    expect(box.y).toBeGreaterThanOrEqual(bar.y - 0.5);
    expect(box.y + box.height).toBeLessThanOrEqual(bar.y + bar.height + 0.5);
    assertClean(await scan(page, `[data-testid="${id}"]`), "the Not live bar");
    await picture(page, info, "cover-notlive-back");

    await page.evaluate(() =>
      (
        window as unknown as { __term: { scrollToBottom(): void } }
      ).__term.scrollToBottom(),
    );
    await expect(page.getByTestId(id)).toHaveAttribute("data-reading", "false");
    expectWhole(await look(page, id), "at the bottom again");
    expect(
      await wordsChanged(page),
      "words put back into the live region",
    ).toEqual([]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
