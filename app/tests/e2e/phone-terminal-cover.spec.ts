import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { assertClean, colourAlpha, scan } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { picture } from "./picture";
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

async function mount(page: Page, cover: "owner" | "not-live"): Promise<void> {
  await installTauriStub(page);
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content: `import { mountTerminalCover } from "/tests/e2e/mount/terminalCover.tsx"; mountTerminalCover(${JSON.stringify(cover)});`,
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
