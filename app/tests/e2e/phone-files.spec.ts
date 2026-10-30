import type { Locator, Page, TestInfo } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { picture } from "./picture";
import { expect, test } from "./strict-page";
import { installTauriStub } from "./tauri-stub";

/**
 * THE PHONE'S FILES PANEL AND FILE EDITOR (DL-521 items 1-10, DL-454), in a
 * real browser at a phone's width, in Chromium and WebKit:
 *
 * - the path line starts where the reader is and goes up one tap at a time;
 *   back is a chevron and a folder's name; the panel's left edge is one edge;
 * - the left-edge swipe goes up a folder, and at the top closes the panel;
 * - search starts in the folder the reader is in, from the first letter, and
 *   widens only when asked; a hit's name keeps at most 75% of its row;
 * - the editor has one bar above the keyboard: Save, Undo, Redo and Hide
 *   keyboard as marks, and no second Save, file name or path;
 * - a linked picture zooms on its own, never the page, and opens full screen
 *   with one close.
 *
 * The phone build's own page needs a paired desktop, so this mounts the app's
 * own drawer, list, editor, strip and bar (`mount/phoneFiles.tsx`), with the
 * desktop's file commands answered at that boundary. The swipe here is the
 * touch events the app listens for, sent by the page; the finger's own swipe
 * is seen on the simulator.
 */

const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

function phoneOnly(info: TestInfo): void {
  test.skip(
    !["mobile-375x667", "webkit-375x667"].includes(info.project.name),
    "judged at a phone's width, once per engine",
  );
}

async function mount(
  page: Page,
  what: "files" | "editor" | "pdf" | "image" | "draft",
): Promise<void> {
  await installTauriStub(page);
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content: `import { mountPhoneFiles } from "/tests/e2e/mount/phoneFiles.tsx"; mountPhoneFiles(${JSON.stringify(what)});`,
  });
  await expect(page.getByTestId(`phone-${what}`)).toBeVisible({
    timeout: 30_000,
  });
  await page.evaluate(() => document.fonts.ready);
}

const drawer = (page: Page) => page.getByRole("dialog", { name: "Sidebar" });
const folderName = (page: Page) => page.getByTestId("explorer-folder-name");
const path = (page: Page) =>
  page.getByRole("navigation", { name: "Folders above" });
const row = (page: Page, name: string) =>
  drawer(page).getByRole("treeitem", { name: new RegExp(`^${name}`) });

/** Taps a folder and waits for the list to settle in it. */
async function into(page: Page, name: string): Promise<void> {
  await row(page, name).click();
  await expect(folderName(page)).toHaveText(name);
  await expect(page.locator("[data-moving]")).toHaveCount(0);
}

/** What the page sent the app: touches from `from` to `to`, one finger. */
async function swipe(
  page: Page,
  from: { x: number; y: number },
  to: { x: number; y: number },
): Promise<void> {
  await page.evaluate(
    ([a, b]) => {
      const send = (type: string, touches: object[], changed: object[]) => {
        const e = new Event(type, { bubbles: true, cancelable: true });
        Object.defineProperty(e, "touches", { value: touches });
        Object.defineProperty(e, "changedTouches", { value: changed });
        document.elementFromPoint(a.x, a.y)?.dispatchEvent(e);
      };
      const start = { clientX: a.x, clientY: a.y };
      const end = { clientX: b.x, clientY: b.y };
      send("touchstart", [start], [start]);
      send("touchend", [], [end]);
    },
    [from, to] as const,
  );
}

/**
 * One finger, as the page sees it: down on the row under `from`, held for
 * `holdMs`, then slid to `to` and lifted. Every event after the first goes to
 * the row it started on, as a touch's pointer events do. `whileHeld` runs
 * after the hold, before the slide.
 */
async function finger(
  page: Page,
  from: { x: number; y: number },
  to: { x: number; y: number },
  holdMs: number,
  whileHeld?: () => Promise<void>,
): Promise<void> {
  const send = (type: string, at: { x: number; y: number }) =>
    page.evaluate(
      ([type, at, start]) => {
        const w = window as unknown as { __finger?: Element | null };
        if (type === "pointerdown") {
          w.__finger = document.elementFromPoint(start.x, start.y);
        }
        w.__finger?.dispatchEvent(
          new PointerEvent(type, {
            bubbles: true,
            cancelable: true,
            pointerId: 3,
            pointerType: "touch",
            isPrimary: true,
            button: type === "pointermove" ? -1 : 0,
            clientX: at.x,
            clientY: at.y,
          }),
        );
      },
      [type, at, from] as const,
    );
  await send("pointerdown", from);
  if (holdMs > 0) {
    await page.waitForTimeout(holdMs);
    // A held finger is never quite still: a stir too small to count as a
    // slide, which a row's menu takes as the person not asking for it.
    await send("pointermove", { x: from.x, y: from.y + 2 });
  }
  if (whileHeld) await whileHeld();
  const steps = 8;
  for (let i = 1; i <= steps; i += 1) {
    await send("pointermove", {
      x: from.x + ((to.x - from.x) * i) / steps,
      y: from.y + ((to.y - from.y) * i) / steps,
    });
  }
  await send("pointerup", to);
}

/** The left edge of each element, in CSS px. */
async function lefts(locators: Locator[]): Promise<number[]> {
  return Promise.all(
    locators.map(async (l) => (await l.boundingBox())?.x ?? Number.NaN),
  );
}

test.describe("the phone's Files panel", () => {
  test.describe.configure({ timeout: 90_000 });

  test("the path line goes up from where the reader is, and the panel keeps one left edge", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await mount(page, "files");
    await expect(drawer(page)).toBeVisible();
    // At the top there is nowhere to go up to, so no path line.
    await expect(path(page)).toHaveCount(0);
    await into(page, "src");
    await into(page, "lib");
    await into(page, "deep");

    // Short: the two nearest folders, then the rest behind one control.
    await expect(path(page).getByRole("button")).toHaveText([
      "lib",
      "src",
      "…",
    ]);
    expect(
      await path(page)
        .getByRole("button")
        .evaluateAll((bs) => bs.map((b) => b.getAttribute("aria-label"))),
    ).toEqual(["Up to lib", "Up to src", "More folders above"]);
    // Back is a chevron and a name: no words around it.
    await expect(drawer(page)).not.toContainText("Back to");
    // One line, not a row of back buttons: one chevron leads it, on back.
    await expect(path(page).locator("svg")).toHaveCount(1);
    await expect(page.getByTestId("explorer-back").locator("svg")).toHaveCount(
      1,
    );

    // The folder's name is the panel's title: a heading, larger than a row's
    // name, in the text colour, at the normal weight. Bold marks what needs
    // the person, never structure (DL-598 item 4).
    const title = page.getByRole("heading", { name: "deep" });
    await expect(title).toHaveAttribute("data-testid", "explorer-folder-name");
    const looks = await title.evaluate((el) => {
      const cs = getComputedStyle(el);
      const probe = document.createElement("span");
      probe.className = "text-foreground font-normal";
      document.body.append(probe);
      const fg = getComputedStyle(probe).color;
      const normal = Number(getComputedStyle(probe).fontWeight);
      probe.remove();
      return {
        size: Number.parseFloat(cs.fontSize),
        weight: Number(cs.fontWeight),
        normal,
        foreground: cs.color === fg,
      };
    });
    const rowSize = await row(page, "x.ts").evaluate((el) =>
      Number.parseFloat(getComputedStyle(el).fontSize),
    );
    expect(looks.size, "title vs a row's name").toBeGreaterThan(rowSize * 1.2);
    expect(looks.weight, "the normal weight").toBe(looks.normal);
    expect(looks.foreground, "the text colour, not a muted grey").toBe(true);

    // One edge, at the phone's margin: the title, the path line's chevron and
    // each row's icon start the same distance in, and that is 16 px.
    const panelLeft =
      (await page.locator('[data-slot="sheet-content"]').boundingBox())?.x ??
      Number.NaN;
    const titleLeft = await title.evaluate((el) => {
      const r = document.createRange();
      r.selectNodeContents(el);
      return r.getBoundingClientRect().left;
    });
    const [chevron, rowIcon] = await lefts([
      page.getByTestId("explorer-back").locator("svg"),
      row(page, "x.ts").locator("img"),
    ]);
    expect(rowIcon - panelLeft, "rows' inset").toBeCloseTo(16, 0);
    expect(Math.abs(titleLeft - rowIcon), "title vs rows").toBeLessThanOrEqual(
      1,
    );
    expect(
      Math.abs(chevron - rowIcon),
      "path line vs rows",
    ).toBeLessThanOrEqual(1);

    await picture(page, info, "files-1-deep");
    const scan = await new AxeBuilder({ page })
      .include('[data-slot="sheet-content"]')
      .withTags(WCAG_TAGS)
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

    // Every control a finger takes is the touch size.
    const small = await drawer(page)
      .getByRole("button")
      .evaluateAll((bs) =>
        bs
          .filter((b) => b.getClientRects().length > 0)
          .map((b) => ({ b, r: b.getBoundingClientRect() }))
          .filter(({ r }) => r.width < 43.5 || r.height < 43.5)
          .map(
            ({ b, r }) =>
              `${b.getAttribute("aria-label") ?? b.textContent} ${r.width}x${r.height}`,
          ),
      );
    expect(small).toEqual([]);

    // A far folder is one tap, from the menu.
    await path(page)
      .getByRole("button", { name: "More folders above" })
      .click();
    await page.getByRole("menuitem", { name: "walk" }).click();
    await expect(folderName(page)).toHaveText("walk");
    await expect(path(page)).toHaveCount(0);

    // And a near one from the line itself.
    await into(page, "src");
    await into(page, "lib");
    await path(page).getByRole("button", { name: "Up to src" }).click();
    await expect(folderName(page)).toHaveText("src");
    await picture(page, info, "files-2-up-to-src");
  });

  /**
   * A menu let go by a tap elsewhere goes, and the panel under it stays: on
   * the simulator, a tap in the panel's empty space to put the path menu away
   * closed the whole Files panel with it. Every menu the panel opens.
   */
  test.describe("with a finger, a tap away from a menu", () => {
    test.use({ hasTouch: true });

    async function tapOn(page: Page, target: Locator): Promise<void> {
      const box = await target.boundingBox();
      expect(box, "a box to tap").not.toBeNull();
      await page.touchscreen.tap(
        (box?.x ?? 0) + (box?.width ?? 0) / 2,
        (box?.y ?? 0) + (box?.height ?? 0) / 2,
      );
    }

    /**
     * Opens the menu, then taps the panel's empty space, below its few rows
     * and its menus. The panel is measured before the menu opens: an open
     * menu hides the rest from the accessibility tree.
     */
    async function putAway(
      page: Page,
      open: () => Promise<Locator>,
    ): Promise<void> {
      const panel = await drawer(page).boundingBox();
      expect(panel).not.toBeNull();
      const empty = {
        x: (panel?.x ?? 0) + (panel?.width ?? 0) / 2,
        y: (panel?.y ?? 0) + (panel?.height ?? 0) * 0.7,
      };
      // Control, read while nothing covers the panel: the spot is inside it
      // and holds no row or control of its own.
      expect(
        await page.evaluate(({ x, y }) => {
          const at = document.elementFromPoint(x, y);
          return {
            inPanel: at?.closest('[data-slot="sheet-content"]') != null,
            onControl: at?.closest('button, [role="treeitem"], input') != null,
          };
        }, empty),
      ).toEqual({ inPanel: true, onControl: false });
      const item = await open();
      await expect(item).toBeVisible();
      await page.touchscreen.tap(empty.x, empty.y);
      await expect(item).toBeHidden();
    }

    test("puts the path menu away and keeps the panel", async ({
      page,
    }, info) => {
      phoneOnly(info);
      await mount(page, "files");
      await into(page, "src");
      await into(page, "lib");
      await into(page, "deep");
      await putAway(page, async () => {
        await tapOn(
          page,
          path(page).getByRole("button", { name: "More folders above" }),
        );
        return page.getByRole("menuitem", { name: "walk" });
      });
      await expect(drawer(page)).toBeVisible();
      await expect(folderName(page)).toHaveText("deep");
      expect(await page.evaluate(() => window.__phoneFiles)).toEqual([]);
      await picture(page, info, "files-path-menu-put-away");
    });

    test("puts the search's filter menu away and keeps the panel", async ({
      page,
    }, info) => {
      phoneOnly(info);
      await mount(page, "files");
      await into(page, "src");
      await tapOn(
        page,
        drawer(page).getByRole("button", { name: "Search files" }),
      );
      const box = drawer(page).getByRole("textbox", { name: "Search files" });
      await expect(box).toBeVisible();
      await putAway(page, async () => {
        await tapOn(page, page.getByTestId("explorer-search-filter"));
        return page.getByRole("menuitemradio").first();
      });
      await expect(drawer(page)).toBeVisible();
      await expect(box).toBeVisible();
      expect(await page.evaluate(() => window.__phoneFiles)).toEqual([]);
      await picture(page, info, "files-filter-menu-put-away");
    });
  });

  /**
   * With the keyboard up the panel is the list and the one bar above the
   * keyboard, as an iPhone's own screens are: no panel tabs floating over the
   * keyboard, no empty band under the list, and a bar that is the panel's last
   * row rather than one running on under the dimmed screen beside it.
   */
  test("with the keyboard up, the panel ends at a bar of its own width", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await page.addInitScript(fakeKeyboard);
    await mount(page, "files");
    await mountPhoneHandling(page);
    // The home bar's inset, which a browser reports as none.
    await page.evaluate(() =>
      document.documentElement.style.setProperty("--safe-bottom", "34px"),
    );
    await into(page, "src");
    const rail = drawer(page).getByRole("toolbar", { name: "Sidebar panels" });
    await expect(rail).toBeVisible();

    await drawer(page).getByRole("button", { name: "Search files" }).click();
    const box = drawer(page).getByRole("textbox", { name: "Search files" });
    await box.focus();
    const size = page.viewportSize() ?? { width: 375, height: 667 };
    await showKeyboard(page, Math.round(size.height * 0.4));
    const bar = page.getByRole("toolbar", { name: "Keyboard keys" });
    await expect(bar).toBeVisible();

    // The panel's tabs give way to the keyboard.
    await expect(rail).toBeHidden();
    const panel = await page
      .locator('[data-slot="sheet-content"]')
      .boundingBox();
    const barBox = await bar.boundingBox();
    if (panel === null || barBox === null) throw new Error("not laid out");
    // The bar spans the panel, not the screen.
    expect(barBox.width).toBeLessThan(size.width - 10);
    // Exactly: on the simulator a bar about a point wider than the panel
    // showed past its edge over the dimmed screen. The box, and the edge
    // each one paints: the panel's fill stops inside its own right border.
    const edges = await page.evaluate(() => {
      const read = (el: Element | null) => {
        if (el === null) throw new Error("not on the page");
        const r = el.getBoundingClientRect();
        const cs = getComputedStyle(el);
        const border = Number.parseFloat(cs.borderRightWidth);
        return {
          left: r.left,
          right: r.right,
          fillRight:
            cs.backgroundClip === "border-box" ? r.right : r.right - border,
          border,
          borderColor: border > 0 ? cs.borderRightColor : "none",
        };
      };
      return {
        panel: read(document.querySelector('[data-slot="sheet-content"]')),
        bar: read(document.querySelector('[data-testid="keyboard-bar"]')),
      };
    });
    expect
      .soft(Math.abs(edges.bar.left - edges.panel.left), "left edges apart")
      .toBeLessThanOrEqual(0.01);
    expect
      .soft(Math.abs(edges.bar.right - edges.panel.right), "right edges apart")
      .toBeLessThanOrEqual(0.01);
    expect
      .soft(
        Math.abs(edges.bar.fillRight - edges.panel.fillRight),
        "painted fills' right ends apart",
      )
      .toBeLessThanOrEqual(0.01);
    expect
      .soft(edges.bar.borderColor, "right edge's line")
      .toBe(edges.panel.borderColor);
    info.annotations.push({
      type: "edges",
      description: JSON.stringify(edges),
    });
    // And the panel's content runs down to it: no band between.
    const contentBottom = await page
      .locator('[data-slot="sheet-content"] [data-sidebar-group]')
      .evaluate((el) => el.getBoundingClientRect().bottom);
    expect(Math.abs(contentBottom - barBox.y), "gap over the bar").toBeLessThan(
      1.5,
    );
    await picture(page, info, "files-keyboard-up");

    // Hide keyboard brings the tabs back.
    await bar.getByRole("button", { name: "Hide keyboard" }).click();
    await showKeyboard(page, 0);
    await expect(bar).toBeHidden();
    await expect(rail).toBeVisible();
  });

  /**
   * A guarded folder's path is long; its end is what tells one from another.
   * On the simulator two under one build volume read "/Volumes/<volume>…" and
   * nothing more, the same for both. The
   * path gives way at its start, so its last folders and the name stay.
   */
  test("a skipped folder's path gives way at its start, keeping its end", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await mount(page, "files");
    await drawer(page).getByRole("button", { name: "Search files" }).click();
    const box = drawer(page).getByRole("textbox", { name: "Search files" });
    await box.fill("a");
    const skipped = drawer(page).getByTestId(
      "explorer-search-skipped-protected",
    );
    await expect(skipped).toHaveText("1 protected folder skipped");
    await skipped.click();
    const line = drawer(page).locator("li", { hasText: "Pics.photoslibrary" });
    await expect(line).toBeVisible();
    const full =
      "/walk/fxc/zeta/a-very-long-folder-name-that-will-not-fit/Pics.photoslibrary";
    await expect(line).toHaveAttribute("title", full);

    const seen = await line.evaluate((li, whole) => {
      // The text node holding the path, whatever wraps it; marks that hold
      // its direction are not characters a reader sees.
      const MARKS = /[‎‏]/g;
      const walker = document.createTreeWalker(li, NodeFilter.SHOW_TEXT);
      let text: Text | null = null;
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        if ((n.textContent ?? "").replace(MARKS, "") === whole)
          text = n as Text;
      }
      if (text === null) return null;
      const raw = text.data;
      let clip: HTMLElement | null = text.parentElement;
      while (clip && getComputedStyle(clip).overflow === "visible")
        clip = clip.parentElement;
      if (clip === null) return null;
      const box = clip.getBoundingClientRect();
      const at = (from: number, to: number) => {
        const r = document.createRange();
        r.setStart(text as Text, from);
        r.setEnd(text as Text, to);
        return r.getBoundingClientRect();
      };
      const shown = [...raw]
        .map((ch, i) => ({ ch, r: at(i, i + 1) }))
        .filter(({ ch }) => !MARKS.test(ch));
      // A character cut away is drawn nowhere: outside the box, or (WebKit)
      // reported with no width at all.
      const drawn = shown.filter(
        ({ r }) => r.width > 0 && r.left >= box.left - 0.5,
      );
      const lastSlash = raw.lastIndexOf("/");
      const name = at(lastSlash + 1, raw.replace(/‎$/, "").length);
      const cs = getComputedStyle(clip);
      const ctx = document.createElement("canvas").getContext("2d");
      if (ctx === null) return null;
      ctx.font = `${cs.fontStyle} ${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
      const ellipsisWidth = ctx.measureText("…").width;
      const firstDrawn = drawn[0]?.r.left ?? Number.NaN;
      return {
        overflows: clip.scrollWidth > clip.clientWidth + 1,
        nameInside:
          name.left >= box.left - 0.5 && name.right <= box.right + 0.5,
        startCut: drawn.length < shown.length && drawn[0]?.ch !== whole[0],
        // The ellipsis then the path, with no gap between them.
        gap: firstDrawn - box.left - ellipsisWidth,
        ellipsis: cs.textOverflow,
        at: {
          box: [box.left, box.right],
          firstDrawn,
          name: [name.left, name.right],
        },
      };
    }, full);
    await picture(page, info, "files-8-skipped-path-end");
    info.annotations.push({ type: "path", description: JSON.stringify(seen) });
    expect(seen, "the path's text and its clipping box").not.toBeNull();
    // Control: the path is longer than its line, so something gives way.
    expect(seen?.overflows).toBe(true);
    expect(seen?.nameInside, "the folder's own name, whole").toBe(true);
    expect(seen?.startCut, "the start gives way").toBe(true);
    expect(seen?.ellipsis).toBe("ellipsis");
    expect(seen?.gap ?? Number.NaN, "gap after the ellipsis, px").toBeLessThan(
      4,
    );
  });

  test("a left-edge swipe goes up a folder, and at the top closes the panel", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await mount(page, "files");
    await into(page, "src");
    await into(page, "lib");
    const edge = { x: 4, y: 400 };
    const across = { x: 200, y: 410 };

    await swipe(page, edge, across);
    await expect(folderName(page)).toHaveText("src");
    await expect(drawer(page)).toBeVisible();
    await swipe(page, edge, across);
    await expect(folderName(page)).toHaveText("walk");
    await expect(drawer(page)).toBeVisible();
    // Control: a swipe that starts away from the edge is no swipe back.
    await swipe(page, { x: 120, y: 400 }, { x: 330, y: 410 });
    await expect(drawer(page)).toBeVisible();
    // At the top it closes the panel.
    await swipe(page, edge, across);
    await expect(drawer(page)).toBeHidden();
    expect(await page.evaluate(() => window.__phoneFiles)).toEqual([
      "drawer shut",
    ]);
  });

  test("a slide moves no folder; a held finger lifts one, the move asks first, and Undo puts it back", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await mount(page, "files");
    const centre = async (name: string) => {
      const box = await row(page, name).boundingBox();
      if (!box) throw new Error(`no box for ${name}`);
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    };
    const src = await centre("src");
    const fxc = await centre("fxc");

    // The incident: a finger slides up from `src` over `fxc` and lifts, on a
    // list too short to scroll. A scroll, never a move.
    await finger(page, src, fxc, 0);
    await expect(page.getByRole("alertdialog")).toHaveCount(0);
    expect(await page.evaluate(() => window.__phoneFiles)).toEqual([]);

    // Held past the long press, the row comes up under the finger.
    await finger(page, src, fxc, 600, async () => {
      await expect(page.getByTestId("explorer-drag-ghost")).toHaveText("src");
      await picture(page, info, "files-move-1-lifted");
    });
    const ask = page.getByRole("alertdialog", { name: "Move this folder?" });
    await expect(ask).toBeVisible();
    // Named from the project's folder down (`inProject`), the part that tells
    // two places in one project apart.
    await expect(ask.getByTestId("explorer-move-from")).toHaveText("walk/src");
    await expect(ask.getByTestId("explorer-move-to")).toHaveText(
      "walk/fxc/src",
    );
    await expect(ask.getByRole("button", { name: "Cancel" })).toBeFocused();
    await picture(page, info, "files-move-2-asks");
    const scan = await new AxeBuilder({ page })
      .include('[role="alertdialog"]')
      .withTags(WCAG_TAGS)
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
    expect(await page.evaluate(() => window.__phoneFiles)).toEqual([]);

    await ask.getByRole("button", { name: "Move folder" }).click();
    // Said inside the drawer, where a finger can reach Undo.
    const notice = drawer(page).getByTestId("explorer-move-notice");
    const undo = notice.getByRole("button", { name: "Undo" });
    await expect(undo).toBeVisible();
    await expect(notice).toContainText("Moved src");
    await expect(notice.getByTestId("explorer-move-to")).toHaveText(
      "walk/fxc/src",
    );
    await picture(page, info, "files-move-3-undo");
    const noticeScan = await new AxeBuilder({ page })
      .include('[data-testid="explorer-move-notice"]')
      .withTags(WCAG_TAGS)
      .analyze();
    expect(noticeScan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
    for (const b of await notice.getByRole("button").all()) {
      const box = await b.boundingBox();
      expect(box?.height ?? 0, "a finger's size").toBeGreaterThanOrEqual(43.5);
    }
    expect(await page.evaluate(() => window.__phoneFiles)).toEqual([
      "moved /walk/src to /walk/fxc/src",
    ]);
    await undo.click();
    await expect(notice).toContainText("Moved src back");
    await picture(page, info, "files-move-4-back");
    expect(await page.evaluate(() => window.__phoneFiles)).toEqual([
      "moved /walk/src to /walk/fxc/src",
      "moved /walk/fxc/src to /walk/src",
    ]);
    await expect(row(page, "src")).toBeVisible();
  });

  /**
   * A move's notice names whole paths, and a long one in a narrow panel runs
   * many lines: it never takes more than half the panel, and its paths scroll
   * there, so the folder list keeps room to read and to drag in. Undo stays
   * in view however long the paths, and a folder name too wide for the panel
   * ends in an ellipsis rather than being cut with no sign.
   */
  test("a move's notice with a long path takes at most half the panel, scrolls its paths, and keeps Undo in view", async ({
    page,
  }, info) => {
    phoneOnly(info);
    // A phone held sideways: the least height the panel is drawn at.
    await page.setViewportSize({ width: 375, height: 400 });
    await mount(page, "files");
    await into(page, "fxc");
    await into(page, "zeta");
    const centre = async (name: string) => {
      const box = await row(page, name).boundingBox();
      if (!box) throw new Error(`no box for ${name}`);
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    };
    await finger(
      page,
      await centre("z.txt"),
      await centre("a-very-long-folder-name"),
      600,
    );
    const notice = drawer(page).getByTestId("explorer-move-notice");
    const undo = notice.getByRole("button", { name: "Undo" });
    await expect(undo).toBeVisible();
    const sizes = await notice.evaluate((el) => {
      const panel = el.parentElement as HTMLElement;
      const detail = el.querySelector(
        '[data-testid="explorer-move-detail"]',
      ) as HTMLElement;
      const box = el.getBoundingClientRect();
      const undoBox = (
        el.querySelector('[data-move-action="undo"]') as HTMLElement
      ).getBoundingClientRect();
      return {
        notice: box.height,
        panel: panel.getBoundingClientRect().height,
        detailWords: detail.scrollHeight,
        detailShown: detail.clientHeight,
        scrolls: getComputedStyle(detail).overflowY,
        undoInside:
          undoBox.top >= box.top - 1 && undoBox.bottom <= box.bottom + 1,
      };
    });
    await picture(page, info, "files-move-notice-capped");
    // The paths need more room than the notice has: the case is real.
    expect(sizes.detailWords, JSON.stringify(sizes)).toBeGreaterThan(
      sizes.detailShown,
    );
    expect(sizes.notice, JSON.stringify(sizes)).toBeLessThanOrEqual(
      sizes.panel / 2 + 1,
    );
    expect(sizes.scrolls).toBe("auto");
    expect(sizes.undoInside, JSON.stringify(sizes)).toBe(true);
    await expect(undo).toBeInViewport({ ratio: 1 });
    // The long name is cut with an ellipsis, and is all there to be read.
    const cut = notice
      .getByTestId("explorer-move-to")
      .locator("[data-clipped]");
    await expect(cut).toHaveText("a-very-long-folder-name-that-will-not-fit");
    expect(await cut.evaluate((el) => getComputedStyle(el).textOverflow)).toBe(
      "ellipsis",
    );
    await cut.focus();
    await expect(page.getByRole("tooltip")).toHaveText(
      "a-very-long-folder-name-that-will-not-fit",
    );
    // Drawn whole on screen, past its fade in.
    const whole = page.locator('[data-slot="tooltip-content"]');
    await expect(whole).toBeInViewport({ ratio: 1 });
    await expect
      .poll(() => whole.evaluate((el) => getComputedStyle(el).opacity))
      .toBe("1");
    await picture(page, info, "files-move-notice-name-on-focus");
    // Escape puts it away, the focus staying where it was.
    await page.keyboard.press("Escape");
    await expect(page.getByRole("tooltip")).toHaveCount(0);
    await expect(cut).toBeFocused();
    expect(await page.evaluate(() => window.__phoneFiles)).toEqual([
      "moved /walk/fxc/zeta/z.txt to /walk/fxc/zeta/a-very-long-folder-name-that-will-not-fit/z.txt",
    ]);
  });

  test("search keeps the panel's one left edge: box, scope, hits and what it says", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await mount(page, "files");
    await into(page, "fxc");
    await into(page, "zeta");
    const panelLeft =
      (await page.locator('[data-slot="sheet-content"]').boundingBox())?.x ??
      Number.NaN;
    const textLeft = (l: Locator) =>
      l.evaluate((el) => {
        const r = document.createRange();
        r.selectNodeContents(el);
        return r.getBoundingClientRect().left;
      });
    // The edge the panel already keeps, read before searching.
    const titleLeft = await textLeft(
      page.getByRole("heading", { name: "zeta" }),
    );
    const [chevron, rowIcon] = await lefts([
      page.getByTestId("explorer-back").locator("svg"),
      drawer(page).getByRole("treeitem").first().locator("img, svg").first(),
    ]);
    expect(rowIcon - panelLeft, "rows' inset").toBeCloseTo(16, 0);
    expect(Math.abs(titleLeft - rowIcon), "title vs rows").toBeLessThanOrEqual(
      1,
    );
    expect(Math.abs(chevron - rowIcon), "path vs rows").toBeLessThanOrEqual(1);

    await drawer(page).getByRole("button", { name: "Search files" }).click();
    const box = drawer(page).getByRole("textbox", { name: "Search files" });
    await box.fill("a");
    const hit = drawer(page)
      .locator("[data-search-hit]")
      .filter({ has: page.locator("img") })
      .first();
    await expect(hit).toBeVisible();
    const scope = drawer(page).getByRole("radiogroup", { name: "Search in" });
    const [boxLeft, scopeLeft, hitIcon] = await lefts([
      box,
      scope,
      hit.locator("img"),
    ]);
    const edges = {
      box: boxLeft - panelLeft,
      scope: scopeLeft - panelLeft,
      hit: hitIcon - panelLeft,
    };
    // Soft, so one run names every part off the edge, not only the first.
    expect.soft(edges.box, "search box's inset").toBeCloseTo(16, 0);
    expect.soft(edges.scope, "scope's inset").toBeCloseTo(16, 0);
    expect.soft(edges.hit, "a hit's icon inset").toBeCloseTo(16, 0);
    await picture(page, info, "files-6-search-one-edge");

    // What the search says starts there too.
    await box.fill("no-such-name-anywhere");
    const none = drawer(page).getByText("No matches", { exact: true });
    await expect(none).toBeVisible();
    expect
      .soft((await textLeft(none)) - panelLeft, "a line said")
      .toBeCloseTo(16, 0);
    await picture(page, info, "files-7-search-no-matches");
  });

  test("search starts where the reader is, from the first letter, and widens on request", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await mount(page, "files");
    await into(page, "fxc");
    await into(page, "zeta");
    await drawer(page).getByRole("button", { name: "Search files" }).click();
    const box = drawer(page).getByRole("textbox", { name: "Search files" });
    await box.fill("a");
    const hits = drawer(page).locator("[data-search-hit]");
    await expect(hits.first()).toBeVisible();
    // A hit is a row, not the ring the Settings search marks its find with.
    expect(
      await hits.evaluateAll(
        (els) =>
          els.filter((e) => getComputedStyle(e).outlineStyle !== "none").length,
      ),
      "hits drawn with an outline",
    ).toBe(0);
    await expect(drawer(page)).not.toContainText("or more letters");
    // Only what is in zeta: nothing from the folders above it.
    expect(
      await hits.evaluateAll((els) =>
        els.map((e) => e.getAttribute("data-search-hit")),
      ),
    ).not.toContain("README.md");
    const scope = drawer(page).getByRole("radiogroup", { name: "Search in" });
    await expect(scope.getByRole("radio", { name: "zeta" })).toHaveAttribute(
      "aria-checked",
      "true",
    );

    // A name keeps at most 75% of its row; the path gives way first.
    const hit = drawer(page).locator(
      `[data-search-hit$="a-rather-long-file-name-for-search-hits.txt"]`,
    );
    const share = await hit.evaluate((el) => {
      const name = el.querySelector("span");
      return (
        (name?.getBoundingClientRect().width ?? 0) /
        el.getBoundingClientRect().width
      );
    });
    expect(share).toBeGreaterThan(0.3);
    expect(share).toBeLessThanOrEqual(0.75 + 0.01);
    await picture(page, info, "files-3-search-here");

    // A list longer than the panel scrolls inside it: the box stays put and
    // nothing runs on under the panel's tabs.
    await scope.getByRole("radio", { name: "Everywhere" }).click();
    await box.fill("t");
    await expect(
      drawer(page).locator('[data-search-hit="fxc/zeta/zt-15.txt"]'),
    ).toBeAttached();
    const fit = await page.evaluate(() => {
      const list = document.querySelector(
        '[data-slot="sheet-content"] [data-slot="scroll-area"]',
      ) as HTMLElement;
      const rail = document.querySelector(
        '[data-slot="sheet-content"] [data-sidebar-rail]',
      ) as HTMLElement;
      const viewport = list.querySelector(
        '[data-slot="scroll-area-viewport"]',
      ) as HTMLElement;
      const chain: string[] = [];
      for (
        let e: HTMLElement | null = viewport;
        e && !e.matches('[data-slot="sheet-content"]');
        e = e.parentElement
      ) {
        chain.push(
          `${e.getAttribute("data-slot") ?? e.tagName} ${Math.round(e.getBoundingClientRect().height)}/${e.scrollHeight}`,
        );
      }
      return {
        listBottom: list.getBoundingClientRect().bottom,
        railTop: rail.getBoundingClientRect().top,
        scrolls: viewport.scrollHeight > viewport.clientHeight,
        chain,
      };
    });
    expect(fit.listBottom, "list's bottom vs the tabs").toBeLessThanOrEqual(
      fit.railTop + 0.5,
    );
    // Control: the hits are more than the panel holds.
    expect(fit.scrolls, `the list scrolls in its own box: ${fit.chain}`).toBe(
      true,
    );
    await expect(box).toBeInViewport();

    await box.fill("re");
    await expect(
      drawer(page).locator('[data-search-hit="README.md"]'),
    ).toBeVisible();
    await picture(page, info, "files-4-search-everywhere");

    const scan = await new AxeBuilder({ page })
      .include('[data-slot="sheet-content"]')
      .withTags(WCAG_TAGS)
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

    // Filter: folders only.
    await drawer(page).getByTestId("explorer-search-filter").click();
    await page.getByRole("menuitemradio", { name: "Folders" }).click();
    await expect(
      drawer(page).locator('[data-search-hit="README.md"]'),
    ).toHaveCount(0);
    await expect(
      drawer(page).getByTestId("explorer-search-filter"),
    ).toHaveAttribute("aria-label", "Filter and sort, changed");
    await picture(page, info, "files-5-search-folders");
  });
});

test.describe("the phone's file editor", () => {
  test.describe.configure({ timeout: 90_000 });

  test("has one bar above the keyboard: Save, Undo, Redo and Hide keyboard", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await mount(page, "editor");
    const strip = page.getByTestId("phone-status-strip");
    await expect(strip).toBeVisible();
    // The strip names no file and no folder: the screen does, at the top.
    await expect(strip).not.toContainText("notes.txt");
    await expect(strip).not.toContainText("walk");

    const content = page.locator(".cm-content");
    await expect(content).toContainText("deep file");
    await content.click();
    const bar = page.getByRole("toolbar", { name: "Keyboard keys" });
    await expect(bar).toBeVisible();
    expect(
      await bar
        .getByRole("button")
        .evaluateAll((bs) => bs.map((b) => b.getAttribute("aria-label"))),
    ).toEqual(["Save", "Undo", "Redo", "Hide keyboard"]);
    // Nothing to save or undo before an edit, and each key says so.
    for (const name of ["Save", "Undo", "Redo"]) {
      await expect(bar.getByRole("button", { name })).toBeDisabled();
    }
    // One bar: the strip gives way while the bar stands.
    await expect(strip).toBeHidden();
    await expect(bar).not.toContainText("notes.txt");

    await page.keyboard.type("X");
    await expect(bar.getByRole("button", { name: "Undo" })).toBeEnabled();
    await expect(bar.getByRole("button", { name: "Save" })).toBeEnabled();
    // One Save on the screen, the bar's.
    await expect(page.getByRole("button", { name: /^Save/ })).toHaveCount(1);
    await picture(page, info, "editor-1-bar");

    const scan = await new AxeBuilder({ page })
      .include('[data-testid="keyboard-bar"]')
      .withTags(WCAG_TAGS)
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

    await bar.getByRole("button", { name: "Save" }).click();
    await expect
      .poll(() => page.evaluate(() => window.__phoneFiles))
      .toEqual(["saved /walk/notes.txt"]);

    await bar.getByRole("button", { name: "Hide keyboard" }).click();
    await expect(bar).toBeHidden();
    await expect(strip).toBeVisible();
    await picture(page, info, "editor-2-keyboard-away");
  });
});

/**
 * Edits the phone kept for a file, offered above it: Restore or Discard over a
 * file that opened, Save as new file or Discard over one that could not, as
 * when it was deleted. Each choice a finger's size, the words whole on a
 * phone's width, and nothing an accessibility scan flags.
 */
test.describe("the phone's offer of kept edits", () => {
  test.describe.configure({ timeout: 90_000 });

  test("over a file that is gone and one that opened, every choice is whole and finger size", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await mount(page, "draft");
    const offers = page.getByRole("alert", { name: /^Unsaved edits from/ });
    await expect(offers).toHaveCount(2);
    const gone = offers.nth(0);
    const opened = offers.nth(1);
    await expect(gone).toContainText("The file could not be opened.");
    await expect(gone.getByRole("button")).toHaveText([
      "Save as new file",
      "Discard",
    ]);
    await expect(opened.getByRole("button")).toHaveText(["Restore", "Discard"]);

    const size = page.viewportSize() ?? { width: 375, height: 667 };
    for (const button of await page.getByRole("button").all()) {
      const box = await button.boundingBox();
      const name = await button.textContent();
      expect(box?.height ?? 0, `${name} height`).toBeGreaterThanOrEqual(43.5);
      expect(box?.width ?? 0, `${name} width`).toBeGreaterThanOrEqual(43.5);
      await expect(button).toBeInViewport({ ratio: 1 });
    }
    // Nothing runs off the side of the phone.
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
    ).toBeLessThanOrEqual(size.width);

    const scan = await new AxeBuilder({ page })
      .include('[data-testid="phone-draft"]')
      .withTags(WCAG_TAGS)
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
    await picture(page, info, "draft-1-offers");

    await gone.getByRole("button", { name: "Save as new file" }).click();
    await gone.getByRole("button", { name: "Discard" }).click();
    await opened.getByRole("button", { name: "Restore" }).click();
    expect(await page.evaluate(() => window.__phoneFiles)).toEqual([
      "save as new",
      "discard unopened",
      "restore",
    ]);
  });
});

test.describe("a linked PDF", () => {
  test.describe.configure({ timeout: 90_000 });

  test("every control in its toolbar sits whole inside the pane's rounded edge", async ({
    page,
  }, info) => {
    test.skip(
      /768x1024/.test(info.project.name),
      "judged at a phone's width and the desktop's, once per engine",
    );
    await mount(page, "pdf");
    const toolbar = page.getByRole("toolbar", { name: "PDF controls" });
    await expect(toolbar.getByTestId("pdf-page-count")).toHaveText(
      "Page 1 of 12",
      { timeout: 30_000 },
    );
    const fit = toolbar.getByRole("button", { name: "Fit width" });
    await expect(fit).toBeVisible();
    await expectWholeInsidePane(page, toolbar, "PDF controls");
    await picture(page, info, "pdf-1-toolbar");
  });
});

/**
 * Every control in `toolbar` sits whole inside the pane's rounded edge, is a
 * finger's size with nothing drawn over it, and the bar passes axe.
 */
async function expectWholeInsidePane(
  page: Page,
  toolbar: Locator,
  name: string,
): Promise<void> {
  {
    // The pane clips at its rounded edge: a control within a corner's
    // radius of its side is cut there, as Fit was on a phone.
    const placed = await toolbar.evaluate((bar) => {
      const pane = bar.closest<HTMLElement>(".overflow-hidden");
      if (pane === null) throw new Error("no clipping pane round the PDF");
      const p = pane.getBoundingClientRect();
      const radius = Number.parseFloat(
        getComputedStyle(pane).borderTopRightRadius,
      );
      const border = Number.parseFloat(getComputedStyle(pane).borderRightWidth);
      return [
        ...bar.querySelectorAll<HTMLElement>("button, p, [data-testid]"),
      ].map((el) => {
        const r = el.getBoundingClientRect();
        return {
          what: el.getAttribute("aria-label") ?? el.textContent?.trim() ?? "",
          fromLeft: r.left - (p.left + border),
          fromRight: p.right - border - r.right,
          radius,
        };
      });
    });
    for (const at of placed) {
      expect(
        at.fromLeft,
        `${at.what} clear of the left edge`,
      ).toBeGreaterThanOrEqual(at.radius);
      expect(
        at.fromRight,
        `${at.what} clear of the right edge`,
      ).toBeGreaterThanOrEqual(at.radius);
    }
    // Every control a finger's size, and nothing drawn over it.
    for (const control of await toolbar.getByRole("button").all()) {
      const box = await control.boundingBox();
      expect(box?.width ?? 0).toBeGreaterThanOrEqual(44);
      expect(box?.height ?? 0).toBeGreaterThanOrEqual(44);
      await expect(control).toBeInViewport({ ratio: 1 });
    }
    const scan = await new AxeBuilder({ page })
      .include(`[role="toolbar"][aria-label="${name}"]`)
      .withTags(WCAG_TAGS)
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
  }
}

/**
 * A PICTURE A CARD LINKS (DL-456): a tall phone screenshot could not be
 * zoomed on the phone (a pinch zoomed the page instead) and its long-press
 * "Save to Photos" crashed the app. The picture here is one of the same size,
 * drawn at test time (`mount/phoneFiles.tsx`). The finger's own pinch, pan and
 * double tap are seen on the simulator; here the pointer events a pinch sends
 * are sent by the page.
 */
test.describe("a linked picture", () => {
  test.describe.configure({ timeout: 90_000 });

  const PICTURE = "tall-picture.png";
  const stage = (page: Page) => page.getByTestId("image-stage").first();
  const img = (page: Page) => page.getByRole("img", { name: PICTURE }).first();

  /** Opens the picture and waits for it to be laid out at its fit size. */
  async function openPicture(page: Page): Promise<void> {
    await mount(page, "image");
    await expect(img(page)).toBeVisible({ timeout: 30_000 });
    await expect
      .poll(() =>
        img(page).evaluate((el) => (el as HTMLImageElement).style.width),
      )
      .not.toBe("");
  }

  /** Two fingers down at `a` and `b`, the second moved to `to`, then up. */
  async function pinch(
    page: Page,
    a: { x: number; y: number },
    b: { x: number; y: number },
    to: { x: number; y: number },
  ): Promise<void> {
    await page
      .getByTestId("image-stage")
      .first()
      .evaluate(
        (el, { a, b, to }) => {
          const surface = el.firstElementChild as HTMLElement;
          const send = (
            type: string,
            id: number,
            p: { x: number; y: number },
          ) =>
            surface.dispatchEvent(
              new PointerEvent(type, {
                bubbles: true,
                cancelable: true,
                pointerId: id,
                pointerType: "touch",
                clientX: p.x,
                clientY: p.y,
              }),
            );
          send("pointerdown", 1, a);
          send("pointerdown", 2, b);
          for (let i = 1; i <= 8; i++) {
            send("pointermove", 2, {
              x: b.x + ((to.x - b.x) * i) / 8,
              y: b.y + ((to.y - b.y) * i) / 8,
            });
          }
          send("pointerup", 2, to);
          send("pointerup", 1, a);
        },
        { a, b, to },
      );
  }

  test("a pinch zooms the picture and never the page around it", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await openPicture(page);
    const header = page.locator("[data-testid=phone-image] > header");
    const headerBefore = await header.boundingBox();
    const before = await img(page).boundingBox();
    if (!before || !headerBefore) throw new Error("picture not laid out");
    await picture(page, info, "image-1-fit");

    const box = await stage(page).boundingBox();
    if (!box) throw new Error("no stage");
    const mid = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    await pinch(
      page,
      { x: mid.x - 40, y: mid.y },
      { x: mid.x + 10, y: mid.y },
      { x: mid.x + 60, y: mid.y },
    );
    await expect(stage(page)).toHaveAttribute("data-zoom", "200");
    const after = await img(page).boundingBox();
    expect(after?.width ?? 0).toBeCloseTo(before.width * 2, 0);
    // The page itself did not zoom, and the chrome kept its size.
    expect(await page.evaluate(() => window.visualViewport?.scale ?? 1)).toBe(
      1,
    );
    expect(await header.boundingBox()).toEqual(headerBefore);
    // One finger scrolls the zoomed picture; two are its own.
    expect(
      await stage(page).evaluate(
        (el) => getComputedStyle(el.firstElementChild as Element).touchAction,
      ),
    ).toBe("pan-x pan-y");
    const scrolled = await stage(page).evaluate((el) => ({
      w: el.scrollWidth > el.clientWidth,
      h: el.scrollHeight > el.clientHeight,
    }));
    expect(scrolled).toEqual({ w: true, h: true });
    await picture(page, info, "image-2-pinched");

    await page
      .getByRole("toolbar", { name: "Picture controls" })
      .getByRole("button", { name: "Fit" })
      .click();
    await expect(stage(page)).toHaveAttribute("data-zoom", "100");
  });

  test("a double click zooms in where it lands, and back to fit", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await openPicture(page);
    await img(page).dblclick();
    await expect(stage(page)).toHaveAttribute("data-zoom", "250");
    await img(page).dblclick();
    await expect(stage(page)).toHaveAttribute("data-zoom", "100");
  });

  test("zooms no further than its bound, however often it is asked", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await openPicture(page);
    const zoomIn = page
      .getByRole("toolbar", { name: "Picture controls" })
      .getByRole("button", { name: "Zoom in" });
    let presses = 0;
    // Pressed until it says it can go no further, which must come.
    while ((await zoomIn.getAttribute("aria-disabled")) !== "true") {
      expect(presses++, "Zoom in never reached its bound").toBeLessThan(20);
      await zoomIn.click();
    }
    const side = await img(page).evaluate((el) =>
      Math.max(
        el.getBoundingClientRect().width,
        el.getBoundingClientRect().height,
      ),
    );
    expect(side).toBeLessThanOrEqual(8192 + 1);
    await expect(stage(page)).toHaveAttribute("data-zoom", "800");
  });

  test("its toolbar sits whole inside the pane and passes axe", async ({
    page,
  }, info) => {
    test.skip(
      /768x1024/.test(info.project.name),
      "judged at a phone's width and the desktop's, once per engine",
    );
    await openPicture(page);
    await expectWholeInsidePane(
      page,
      page.getByRole("toolbar", { name: "Picture controls" }),
      "Picture controls",
    );
  });

  test("full screen covers the page, has one close, closes on Escape, and gives focus back", async ({
    page,
  }, info) => {
    test.skip(
      /768x1024/.test(info.project.name),
      "judged at a phone's width and the desktop's, once per engine",
    );
    await openPicture(page);
    const open = page.getByRole("button", { name: "Full screen" });
    await open.click();
    const dialog = page.getByRole("dialog", { name: PICTURE });
    await expect(dialog).toBeVisible();
    const view = page.viewportSize();
    // Once its opening animation ends, edge to edge.
    await expect
      .poll(() => dialog.boundingBox())
      .toEqual({ x: 0, y: 0, width: view?.width, height: view?.height });
    await expect(dialog.getByRole("button", { name: /close/i })).toHaveCount(1);
    const inside = dialog.getByRole("img", { name: PICTURE });
    await expect(inside).toBeVisible();
    await expect
      .poll(() => inside.evaluate((el) => (el as HTMLImageElement).style.width))
      .not.toBe("");
    const scan = await new AxeBuilder({ page })
      .include("[data-image-fullscreen]")
      .withTags(WCAG_TAGS)
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
    await picture(page, info, "image-3-fullscreen");

    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect(open).toBeFocused();
    await picture(page, info, "image-4-closed");
  });
});
