import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { picture } from "./picture";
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
): Promise<void> {
  await installTauriStub(page);
  await page.setViewportSize({ width, height: 600 });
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

/** Where `el` is drawn, and whether every box that clips it shows all of it. */
async function drawn(page: Page, selector: string) {
  return page
    .locator(selector)
    .first()
    .evaluate((el) => {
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
      return {
        left: box.left,
        right: box.right,
        width: box.width,
        cut,
        onTop: top === el || el.contains(top),
        fold: list?.getAttribute("data-fold") ?? null,
        overflow:
          list === null ? null : list.scrollWidth - list.clientWidth > 1,
      };
    });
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
