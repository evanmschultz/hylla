import type { Page, TestInfo } from "@playwright/test";
import { picture } from "./picture";
import { expect, test } from "./strict-page";
import { installTauriStub } from "./tauri-stub";

/**
 * THE PATH IN THE DESKTOP'S STATUS BAR, in a real browser: at every window
 * width a person uses, the current folder is drawn whole inside the bar and
 * inside the window, and the menu it opens is on screen. A path too long for
 * the bar folds into the "…" menu before it overflows; at 800 px wide it used
 * to push the current folder past the window's right edge, and its menu with
 * it.
 *
 * The real status bar is mounted (`mount/statusBar.tsx`); only the desktop's
 * answers are given in its place.
 */

const HOME = "/Users/someone";
/** Wider than the bar at every width here, 1024 px included. */
const DEEP = `${HOME}/Developer/hylla/hylla/lanes/wt-fepolish-status-bar/app/src/modules/statusbar/components/breadcrumb-parts`;

function oneProjectPerEngine(info: TestInfo): void {
  test.skip(
    !["desktop-1280x800", "webkit-1280x800"].includes(info.project.name),
    "each case sets its own viewport; one project per engine covers them",
  );
}

async function bar(
  page: Page,
  width: number,
  open: { cwd?: string; filePath?: string },
  height = 600,
): Promise<void> {
  await installTauriStub(page);
  await page.setViewportSize({ width, height });
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content: `import { mountStatusBar } from "/tests/e2e/mount/statusBar.tsx"; mountStatusBar(${JSON.stringify({ ...open, home: HOME })});`,
  });
  await expect(
    page.getByTestId("status-host").getByRole("navigation", {
      name: "breadcrumb",
    }),
  ).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => document.fonts.ready);
}

/**
 * Where `el` is drawn, and whether every box that clips it shows all of it,
 * read after `frames` animation frames. The frames and the read are one trip
 * to the page, so a sweep over many widths spends its time in the page.
 */
async function drawn(page: Page, selector: string, frames = 0) {
  if (frames === 0) await page.locator(selector).first().waitFor();
  return page.evaluate(
    async ({ selector, frames }) => {
      for (let i = 0; i < frames; i++) {
        await new Promise((r) => requestAnimationFrame(() => r(null)));
      }
      const el = document.querySelector(selector);
      if (el === null) throw new Error(`nothing drawn matches ${selector}`);
      const box = el.getBoundingClientRect();
      const cut: string[] = [];
      for (let at = el.parentElement; at !== null; at = at.parentElement) {
        if (getComputedStyle(at).overflowX === "visible") continue;
        const clip = at.getBoundingClientRect();
        if (box.left < clip.left - 0.5 || box.right > clip.right + 0.5)
          cut.push(at.tagName.toLowerCase());
      }
      const top = document.elementFromPoint(
        box.left + box.width / 2,
        box.top + box.height / 2,
      );
      const list = el.closest("[data-fold]");
      const name = list?.querySelector("[data-crumb-name]") ?? null;
      return {
        nameCut: name === null ? null : name.scrollWidth > name.clientWidth + 1,
        left: box.left,
        right: box.right,
        width: box.width,
        cut,
        onTop: top === el || el.contains(top),
        fold: list?.getAttribute("data-fold") ?? null,
        overflow:
          list === null ? null : list.scrollWidth - list.clientWidth > 1,
      };
    },
    { selector, frames },
  );
}

for (const width of [520, 800, 1024]) {
  test(`at ${width} px the current folder is drawn whole, and its menu opens on screen`, async ({
    page,
  }, info) => {
    oneProjectPerEngine(info);
    await bar(page, width, { cwd: DEEP });

    const current = await drawn(page, "[aria-current=page]");
    expect(current.cut, "boxes that clip the current folder").toEqual([]);
    expect(current.left).toBeGreaterThanOrEqual(0);
    expect(current.right).toBeLessThanOrEqual(width);
    expect(current.width).toBeGreaterThan(20);
    expect(current.onTop).toBe(true);
    expect(current.overflow, "the path runs past the bar").toBe(false);
    // The whole path is wider than the bar at every width here.
    expect(current.fold).not.toBe("0");

    await page.locator("[aria-current=page]").click();
    const menu = page.getByRole("menu");
    await expect(menu.getByRole("menuitem", { name: "lib" })).toBeVisible();
    const box = await menu.boundingBox();
    if (box === null) throw new Error("the folder's menu is not laid out");
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(width);
    await picture(page, info, `status-path-${width}-menu`);
    await page.keyboard.press("Escape");

    // The folded folders are one press away, and every one is listed.
    await page
      .getByRole("button", { name: "Go to a folder in this path" })
      .click();
    const folded = await page.getByRole("menuitem").allTextContents();
    expect(folded.length).toBeGreaterThan(0);
    const pathMenu = await page.getByRole("menu").boundingBox();
    expect(pathMenu?.x ?? -1).toBeGreaterThanOrEqual(0);
    expect((pathMenu?.x ?? 0) + (pathMenu?.width ?? 0)).toBeLessThanOrEqual(
      width,
    );
    await picture(page, info, `status-path-${width}-folded`);
  });
}

/**
 * The current folder's name gives way before the path folds, so only a bar
 * this narrow, about 140 px for the path, folds it all the way.
 */
const NARROW = 160;
/** DEEP, one folder deeper, its name longer than the bar. */
const LAST = "a-folder-whose-name-alone-fills-the-bar";
const DEEPEST = `${DEEP}/${LAST}`;
/** Every folder above DEEPEST's last, as the "…" menu names them, top first. */
const DEEPEST_PARENTS = ["Home", ...DEEP.slice(HOME.length + 1).split("/")];

test("folded all the way, the bar draws only the menu and the current folder", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await bar(page, NARROW, { cwd: DEEPEST });
  const strip = page.getByTestId("status-host").locator("[data-fold]");
  await expect(strip).toHaveAttribute("data-fold", "2");
  // Nothing of the path is drawn but the menu's button and the last folder.
  expect(
    await strip
      .getByRole("button")
      .evaluateAll((all) =>
        all.map((b) => b.getAttribute("aria-label") ?? b.textContent?.trim()),
      ),
  ).toEqual(["Go to a folder in this path", LAST]);
  const current = await drawn(page, "[aria-current=page]");
  // Its name may end in an ellipsis inside its own box, never past the bar.
  expect(current.cut.filter((c) => c !== "span")).toEqual([]);
  expect(current.left).toBeGreaterThanOrEqual(0);
  expect(current.right).toBeLessThanOrEqual(NARROW);
  expect(current.onTop).toBe(true);
  expect(current.overflow, "the path runs past the bar").toBe(false);

  // Every folder above it is in the menu, in order.
  await page
    .getByRole("button", { name: "Go to a folder in this path" })
    .click();
  await expect(page.getByRole("menuitem")).toHaveText(DEEPEST_PARENTS);
  await picture(page, info, `status-path-${NARROW}-deepest`);
});

// A deep path in a short window: the menu drew 564 px tall in a 600 px window,
// taller than the room above the bar, so its top folders were off screen.
test("in a short window the folded folders' menu stops at the folder menu's height and scrolls", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await bar(page, 520, { cwd: DEEPEST }, 400);
  await page
    .getByRole("button", { name: "Go to a folder in this path" })
    .click();
  const menu = page.getByRole("menu");
  // Folded once: Home stays in the bar and every folder below it is here.
  await expect(menu.getByRole("menuitem")).toHaveText(DEEPEST_PARENTS.slice(1));
  const held = await menu.evaluate((el) => {
    const box = el.getBoundingClientRect();
    return {
      top: box.top,
      bottom: box.bottom,
      height: box.height,
      scrolls: el.scrollHeight > el.clientHeight + 1,
      overflowY: getComputedStyle(el).overflowY,
    };
  });
  // max-h-72: 18rem, as the current folder's own menu.
  expect(held.height).toBeLessThanOrEqual(288.5);
  expect(held.top).toBeGreaterThanOrEqual(0);
  expect(held.bottom).toBeLessThanOrEqual(400);
  expect(held.scrolls, "more folders than fit, so the menu scrolls").toBe(true);
  expect(held.overflowY).toBe("auto");
  // The folder furthest down is reached by scrolling, and lands on screen.
  const last = menu.getByRole("menuitem").last();
  await last.scrollIntoViewIfNeeded();
  await expect(last).toBeInViewport();
  await picture(page, info, "status-path-520x400-folded-menu");
});

test("a short path is drawn whole, with no menu of folded folders", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await bar(page, 1024, { cwd: `${HOME}/code` });
  const current = await drawn(page, "[aria-current=page]");
  expect(current.fold).toBe("0");
  await expect(
    page.getByRole("button", { name: "Go to a folder in this path" }),
  ).toHaveCount(0);
  await expect(
    page.getByTestId("status-host").getByRole("button", { name: "Home" }),
  ).toBeVisible();
});

test("the bar unfolds the path when the window widens", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  // Too wide for the bar at 520 px, and narrow enough to fit at 1280.
  await bar(page, 520, {
    cwd: `${HOME}/Developer/hylla/hylla/lanes/wt-fepolish/app/src/modules`,
  });
  const narrow = (await drawn(page, "[aria-current=page]")).fold;
  await page.setViewportSize({ width: 1280, height: 600 });
  await expect(page.locator("[data-fold]")).toHaveAttribute("data-fold", "0");
  expect(narrow).not.toBe("0");
  expect((await drawn(page, "[aria-current=page]")).overflow).toBe(false);
});

// The name shrank before the path overflowed, so the path never folded: a
// deep "a.ts" read "a." beside every folder above it.
test("at every width the folders fold before the file name is cut", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  const path = `${HOME}/Developer/hylla/app/src/modules/statusbar/a.ts`;
  await bar(page, 1280, { filePath: path });
  const cutWhileFolders: number[] = [];
  let seen = 0;
  const at = async (width: number) => {
    await page.setViewportSize({ width, height: 600 });
    // Each fold is a resize, then a render, then a measure: four frames.
    const drawnAt = await drawn(page, "[aria-current=page]", 4);
    if (drawnAt.nameCut && drawnAt.fold !== "2") cutWhileFolders.push(width);
    if (drawnAt.nameCut) seen++;
    return drawnAt.fold;
  };
  let before = await at(1280);
  for (let width = 1272; width >= 200; width -= 8) {
    const fold = await at(width);
    // The path folds within a few pixels of where the name is first cut, a
    // band an 8 px step can step over on one font and land in on another.
    // Each width between the two folds is drawn too.
    if (fold !== before) {
      for (let px = width + 7; px > width; px--) await at(px);
      await at(width);
    }
    before = fold;
  }
  expect(cutWhileFolders, "widths where the name was cut first").toEqual([]);
  // The sweep reached widths narrow enough to cut it.
  expect(seen).toBeGreaterThan(0);
});

for (const width of [520, 800]) {
  test(`at ${width} px an open file's name is drawn inside the window`, async ({
    page,
  }, info) => {
    oneProjectPerEngine(info);
    await bar(page, width, { filePath: `${DEEP}/CwdBreadcrumb.tsx` });
    const name = await drawn(page, "[aria-current=page]");
    expect(name.cut.filter((c) => c !== "span")).toEqual([]);
    expect(name.right).toBeLessThanOrEqual(width);
    expect(name.width).toBeGreaterThan(20);
    await picture(page, info, `status-path-${width}-file`);
  });
}
