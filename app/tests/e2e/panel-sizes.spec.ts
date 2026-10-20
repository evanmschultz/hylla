import { writeFileSync } from "node:fs";
import type { Page } from "@playwright/test";
import { collectPageErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import { installTauriShellBridge } from "./tauri-shell-bridge";
import { moveViewToSidebar } from "./view-dock";

/**
 * EVERY PANEL KEEPS THE SIZE THE PERSON GAVE IT (DL-606). A sidebar dragged
 * to a width comes back at exactly that width after a narrow window, being
 * hidden and shown, a reload and the window losing focus. Only the person's
 * own drag changes it.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** Every error the page throws; a size kept by a loop is not kept. */
let thrown: string[] = [];

test.beforeEach(({ page }) => {
  thrown = collectPageErrors(page);
});
test.afterEach(() => {
  expect(thrown, thrown.join("\n")).toEqual([]);
});

async function openShell(page: Page): Promise<void> {
  await installTauriShellBridge(page, BACKEND, {});
  await page.goto("/", { waitUntil: "load" });
  await expect(
    page.getByRole("complementary", { name: "Workspace" }),
  ).toBeVisible();
}

const width = (page: Page, name: string) =>
  page
    .getByRole("complementary", { name })
    .evaluate((el) => Math.round(el.getBoundingClientRect().width));

/** Two frames: the group lays out, then React draws what it reported. */
const settle = (page: Page) =>
  page.evaluate(
    () =>
      new Promise((r) =>
        requestAnimationFrame(() => requestAnimationFrame(() => r(null))),
      ),
  );

/** Drags the handle `which` (0: the left sidebar's, 1: the right's) to `x`. */
async function dragTo(page: Page, which: 0 | 1, x: number): Promise<void> {
  const handle = page.locator('[data-slot="resizable-handle"]').nth(which);
  const box = await handle.boundingBox();
  if (!box) throw new Error(`no handle ${which}`);
  const y = box.y + box.height / 2;
  await page.mouse.move(box.x + box.width / 2, y);
  await page.mouse.down();
  await page.mouse.move(x, y, { steps: 6 });
  await page.mouse.up();
  await settle(page);
}

test.describe("panel sizes are the person's (DL-606)", () => {
  // One saved layout on the one devserver: each test sets it, so none runs
  // beside another.
  test.describe.configure({ mode: "serial" });
  test("a sidebar keeps the width it was dragged to, through a narrow window, a fold, a focus change and a reload", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "both sidebars and room to squeeze them need the wide window",
    );
    await openShell(page);
    const seen: Record<string, number> = {};
    try {
      await dragTo(page, 0, 340);
      const set = await width(page, "Workspace");
      seen.set = set;
      expect(set, "the drag set a width").toBeGreaterThan(300);

      // A narrow window draws it smaller, or not; once room is back it is the
      // person's width again, never one the window chose.
      seen.hyllaAtSet = await width(page, "Hylla");
      await page.setViewportSize({ width: 820, height: 800 });
      await settle(page);
      seen.narrow = await width(page, "Workspace");
      seen.hyllaNarrow = await width(page, "Hylla");
      await page.setViewportSize({ width: 1280, height: 800 });
      await settle(page);
      await page.waitForTimeout(300);
      seen.wideAgain = await width(page, "Workspace");
      seen.hyllaWideAgain = await width(page, "Hylla");
      expect(seen.wideAgain).toBe(set);

      // Hidden and shown: back at that exact width.
      await page.getByRole("button", { name: "Toggle sidebar" }).click();
      await settle(page);
      await page.getByRole("button", { name: "Toggle sidebar" }).click();
      await settle(page);
      seen.reshown = await width(page, "Workspace");
      expect(seen.reshown).toBe(set);

      // The window losing focus and getting it back changes nothing.
      await page.evaluate(() => {
        window.dispatchEvent(new Event("blur"));
        window.dispatchEvent(new Event("focus"));
      });
      await settle(page);
      seen.refocused = await width(page, "Workspace");
      expect(seen.refocused).toBe(set);

      // A narrow window, then a reload while it is narrow, then room again:
      // what the window forced was never saved over the person's width.
      await page.setViewportSize({ width: 820, height: 800 });
      await settle(page);
      await page.waitForTimeout(600);
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.reload({ waitUntil: "load" });
      await expect(
        page.getByRole("complementary", { name: "Workspace" }),
      ).toBeVisible();
      await settle(page);
      seen.reloaded = await width(page, "Workspace");
      expect(seen.reloaded).toBe(set);
      await page.screenshot({
        path: testInfo.outputPath("panel-sizes-kept.png"),
      });
    } finally {
      writeFileSync(
        testInfo.outputPath("panel-sizes.json"),
        JSON.stringify(seen, null, 2),
      );
      // Put the shared layout back for the specs that follow.
      await dragTo(page, 0, 260).catch(() => {});
      await page.waitForTimeout(600);
    }
  });

  test("a window narrowed and widened never folds a sidebar the person left open, not for one frame", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "both sidebars open need the wide window",
    );
    await openShell(page);
    // Both open, as the person left them.
    for (const name of ["Workspace", "Hylla"])
      await expect(
        page.getByRole("complementary", { name }),
      ).not.toHaveAttribute("data-folded", "true");
    // Every fold drawn, however briefly: a fold flashed and taken back still
    // hides the sidebar's contents and draws them in again.
    await page.evaluate(() => {
      const w = window as unknown as { folds: string[] };
      w.folds = [];
      new MutationObserver((records) => {
        for (const r of records)
          for (const n of [r.target, ...r.addedNodes])
            if (
              n instanceof Element &&
              n.matches("aside[data-sidebar-group][data-folded]")
            )
              w.folds.push(n.getAttribute("data-sidebar-group") ?? "?");
      }).observe(document.body, {
        subtree: true,
        childList: true,
        attributes: true,
        attributeFilter: ["data-folded"],
      });
    });
    for (const w of [1100, 900, 800, 1280, 820, 1280]) {
      await page.setViewportSize({ width: w, height: 800 });
      await settle(page);
      await page.waitForTimeout(150);
    }
    const folds = await page.evaluate(
      () => (window as unknown as { folds: string[] }).folds,
    );
    expect(folds, "sidebars folded by the window alone").toEqual([]);
  });

  test("a window shaken fast through sizes ends with each sidebar at its own width", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "both sidebars open need the wide window",
    );
    await openShell(page);
    const before = {
      Workspace: await width(page, "Workspace"),
      Hylla: await width(page, "Hylla"),
    };
    // As fast as a hand drags a window edge: no settling between sizes. Each
    // width keeps the docked layout; below it the sidebars become drawers,
    // and one too narrow for both on their return starts folded, by design.
    for (const w of [900, 1300, 800, 1100, 820, 1280])
      await page.setViewportSize({ width: w, height: 800 });
    await settle(page);
    await page.waitForTimeout(600);
    expect({
      Workspace: await width(page, "Workspace"),
      Hylla: await width(page, "Hylla"),
    }).toEqual(before);
  });

  /**
   * DL-606 below 768 px: a desktop window that narrow stays the desktop
   * layout, and whatever it squeezes comes back as the person left it once
   * the window is wide again: no sidebar folded, no width changed. Slow, one
   * size at a time, and shaken as fast as a hand drags a window edge.
   */
  for (const [how, widths, settleEach] of [
    ["one size at a time", [600, 1280], true],
    ["shaken fast", [900, 600, 1300, 500, 1100, 700, 1280], false],
  ] as const) {
    test(`a window under 768 px, ${how}, leaves every sidebar open at its own width`, async ({
      page,
    }, testInfo) => {
      test.skip(
        testInfo.project.name !== "desktop-1280x800",
        "both sidebars open need the wide window",
      );
      await openShell(page);
      for (const name of ["Workspace", "Hylla"])
        await expect(
          page.getByRole("complementary", { name }),
        ).not.toHaveAttribute("data-folded", "true");
      const before = {
        Workspace: await width(page, "Workspace"),
        Hylla: await width(page, "Hylla"),
      };
      for (const w of widths) {
        await page.setViewportSize({ width: w, height: 800 });
        if (settleEach) {
          await settle(page);
          await page.waitForTimeout(300);
        }
      }
      await settle(page);
      await page.waitForTimeout(600);
      const folded = await page
        .locator('aside[data-sidebar-group][data-folded="true"]')
        .count();
      const after = {
        Workspace: await width(page, "Workspace"),
        Hylla: await width(page, "Hylla"),
      };
      await page.screenshot({
        path: testInfo.outputPath(`under-768-${how.replace(/ /g, "-")}.png`),
      });
      expect(folded, "sidebars left folded").toBe(0);
      expect(after).toEqual(before);
    });
  }

  /**
   * The app's own first window, 800 by 600, starts the Hylla sidebar folded
   * (two sidebars need 1024). Once the person opens it, a window narrowed
   * under 768 and widened again gives it back open, at its width.
   */
  test("in the app's 800-wide first window, a Hylla sidebar the person opened comes back open after a window under 768", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "sets its own window size: one project runs it",
    );
    await page.setViewportSize({ width: 800, height: 600 });
    await openShell(page);
    const hylla = page.getByRole("complementary", { name: "Hylla" });
    const unfold = hylla.getByRole("button", { name: "Show Hylla" });
    await expect(async () => {
      if (await unfold.isVisible()) await unfold.click();
      await expect(hylla).not.toHaveAttribute("data-folded", "true", {
        timeout: 1_000,
      });
    }).toPass({ timeout: 20_000 });
    await settle(page);
    await page.waitForTimeout(300);
    const before = await width(page, "Hylla");
    for (const w of [360, 800, 480, 360, 800]) {
      await page.setViewportSize({ width: w, height: 600 });
      await settle(page);
      await page.waitForTimeout(250);
    }
    await page.waitForTimeout(600);
    await page.screenshot({
      path: testInfo.outputPath("hylla-back-open-800.png"),
    });
    await expect(hylla).not.toHaveAttribute("data-folded", "true");
    expect(await width(page, "Hylla")).toBe(before);
  });

  /**
   * Found by the entropy pass on the real app (DL-576): a Hylla sidebar open
   * at quit came back folded in the 800-wide window, because a window under
   * 1024 started it folded whatever the saved layout said.
   */
  test("in the 800-wide window, a Hylla sidebar open when the app went away is open when it comes back", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "sets its own window size: one project runs it",
    );
    await page.setViewportSize({ width: 800, height: 600 });
    await openShell(page);
    const hylla = page.getByRole("complementary", { name: "Hylla" });
    const unfold = hylla.getByRole("button", { name: "Show Hylla" });
    await expect(async () => {
      if (await unfold.isVisible()) await unfold.click();
      await expect(hylla).not.toHaveAttribute("data-folded", "true", {
        timeout: 1_000,
      });
    }).toPass({ timeout: 20_000 });
    await settle(page);
    // Past the layout's quiet period, so the open sidebar is the saved one.
    await page.waitForTimeout(1_000);
    const before = await width(page, "Hylla");
    await page.reload({ waitUntil: "load" });
    await expect(hylla).toBeVisible({ timeout: 30_000 });
    await settle(page);
    await page.waitForTimeout(600);
    await page.screenshot({
      path: testInfo.outputPath("hylla-open-after-reload-800.png"),
    });
    await expect(hylla).not.toHaveAttribute("data-folded", "true");
    expect(await width(page, "Hylla")).toBe(before);
  });

  test("the board beside the tabs keeps its width through a window under 768 px and a fast shake", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "a view beside the tabs needs the wide window",
    );
    test.setTimeout(120_000);
    await openShell(page);
    const hylla = page.getByRole("complementary", { name: "Hylla" });
    await hylla
      .getByRole("toolbar", { name: "Hylla panels" })
      .getByRole("button", { name: "Board" })
      .click();
    await page
      .locator('aside [data-feature-surface="kanban"]')
      .getByRole("button", { name: "Expand board" })
      .click();
    const board = page.locator('[data-main-view="board"]');
    await expect(board).toBeVisible();
    await settle(page);
    await page.waitForTimeout(300);
    const boardWidth = () =>
      board.evaluate((el) => Math.round(el.getBoundingClientRect().width));
    try {
      // The person's own width, dragged as they would.
      const handle = board.locator(
        "xpath=ancestor::*[@data-panel][1]/preceding-sibling::*[@data-slot='resizable-handle'][1]",
      );
      const box = await handle.boundingBox();
      if (!box) throw new Error("the board has no handle");
      const y = box.y + box.height / 2;
      await page.mouse.move(box.x + box.width / 2, y);
      await page.mouse.down();
      await page.mouse.move(box.x - 70, y, { steps: 6 });
      await page.mouse.up();
      await settle(page);
      await page.waitForTimeout(300);
      const set = await boardWidth();
      await page.setViewportSize({ width: 600, height: 800 });
      await settle(page);
      await page.waitForTimeout(300);
      await page.setViewportSize({ width: 1280, height: 800 });
      await settle(page);
      await page.waitForTimeout(600);
      expect(await boardWidth(), "after a window under 768").toBe(set);
      for (const w of [900, 600, 1300, 500, 1100, 700, 1280])
        await page.setViewportSize({ width: w, height: 800 });
      await settle(page);
      await page.waitForTimeout(600);
      expect(await boardWidth(), "after a fast shake").toBe(set);
    } finally {
      await moveViewToSidebar(page, board, "board");
      await page.waitForTimeout(600);
    }
  });

  test("the board beside the tabs keeps the width it was dragged to, through minimize, a narrow window and a reload", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "a view beside the tabs needs the wide window",
    );
    test.setTimeout(120_000);
    await openShell(page);
    const hylla = page.getByRole("complementary", { name: "Hylla" });
    await hylla
      .getByRole("toolbar", { name: "Hylla panels" })
      .getByRole("button", { name: "Board" })
      .click();
    await page
      .locator('aside [data-feature-surface="kanban"]')
      .getByRole("button", { name: "Expand board" })
      .click();
    const board = page.locator('[data-main-view="board"]');
    await expect(board).toBeVisible();
    await settle(page);
    const boardWidth = () =>
      board.evaluate((el) => Math.round(el.getBoundingClientRect().width));
    const seen: Record<string, number> = {};
    try {
      const handle = board.locator(
        "xpath=ancestor::*[@data-panel][1]/preceding-sibling::*[@data-slot='resizable-handle'][1]",
      );
      const box = await handle.boundingBox();
      if (!box) throw new Error("the board has no handle");
      const y = box.y + box.height / 2;
      await page.mouse.move(box.x + box.width / 2, y);
      await page.mouse.down();
      await page.mouse.move(box.x - 90, y, { steps: 6 });
      await page.mouse.up();
      await settle(page);
      const set = await boardWidth();
      seen.set = set;

      await board.getByRole("button", { name: "Minimize board" }).click();
      await settle(page);
      await page.getByRole("button", { name: "Show board" }).click();
      await settle(page);
      await page.waitForTimeout(200);
      seen.restored = await boardWidth();
      expect(seen.restored).toBe(set);

      await page.setViewportSize({ width: 900, height: 800 });
      await settle(page);
      await page.setViewportSize({ width: 1280, height: 800 });
      await settle(page);
      await page.waitForTimeout(200);
      seen.wideAgain = await boardWidth();
      expect(seen.wideAgain).toBe(set);

      await page.waitForTimeout(600);
      await page.reload({ waitUntil: "load" });
      await expect(board).toBeVisible();
      await settle(page);
      seen.reloaded = await boardWidth();
      expect(seen.reloaded).toBe(set);
      await page.screenshot({
        path: testInfo.outputPath("panel-sizes-board-kept.png"),
      });
    } finally {
      writeFileSync(
        testInfo.outputPath("panel-sizes-board.json"),
        JSON.stringify(seen, null, 2),
      );
      await moveViewToSidebar(page, board, "board");
      await page.waitForTimeout(600);
    }
  });

  /**
   * At every window width, each sidebar left open is drawn at least at its
   * least width (DL-615), or is folded: never squeezed under it, where the
   * layout would fold it later from inside its own size report and the
   * browser reports a size-watcher loop. Widths step through the edge where
   * two sidebars at their least stop fitting.
   */
  test("at every window width, an open sidebar is never drawn under its least width", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.use.viewport?.width !== 1280,
      "steps the window down from 1280: the desktop projects run it",
    );
    test.setTimeout(120_000);
    await openShell(page);
    const hylla = page.getByRole("complementary", { name: "Hylla" });
    const unfold = hylla.getByRole("button", { name: "Show Hylla" });
    if (await unfold.isVisible()) await unfold.click();
    const squeezed: string[] = [];
    for (let w = 900; w >= 600; w -= 4) {
      await page.setViewportSize({ width: w, height: 800 });
      await settle(page);
      await settle(page);
      for (const name of ["Workspace", "Hylla"]) {
        const aside = page.getByRole("complementary", { name });
        if ((await aside.getAttribute("data-folded")) === "true") continue;
        const px = await width(page, name);
        if (px < 219)
          squeezed.push(
            `${w}: ${name} ${px}, row ${await page
              .locator("[data-group]")
              .first()
              .evaluate((g) =>
                [...g.children]
                  .map((c) => Math.round(c.getBoundingClientRect().width))
                  .join("+"),
              )}`,
          );
      }
    }
    await page.setViewportSize({ width: 1280, height: 800 });
    await settle(page);
    await page.waitForTimeout(600);
    expect(squeezed, "open sidebars drawn under 220 px").toEqual([]);
  });

  /**
   * Both sidebars open at their least width (DL-615) in a window too narrow
   * for both: one folds and the other stays wide enough to use, never both
   * drawn too narrow to use; with room back, both are open at the widths the
   * person gave them (DL-606).
   */
  test("a window too narrow for both sidebars folds one, and gives both back with room", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "sets its own window size: one project runs it",
    );
    // The app's own first window; the person opens the second sidebar.
    await page.setViewportSize({ width: 800, height: 600 });
    await openShell(page);
    const sides = ["Workspace", "Hylla"] as const;
    const hylla = page.getByRole("complementary", { name: "Hylla" });
    const unfold = hylla.getByRole("button", { name: "Show Hylla" });
    await expect(async () => {
      if (await unfold.isVisible()) await unfold.click();
      for (const name of sides)
        await expect(
          page.getByRole("complementary", { name }),
        ).not.toHaveAttribute("data-folded", "true", { timeout: 1_000 });
    }).toPass({ timeout: 20_000 });
    await settle(page);
    await page.waitForTimeout(300);
    const before = {
      Workspace: await width(page, "Workspace"),
      Hylla: await width(page, "Hylla"),
    };
    const state = async () => {
      const out: Record<string, string> = {};
      for (const name of sides) {
        const aside = page.getByRole("complementary", { name });
        out[name] =
          (await aside.getAttribute("data-folded")) === "true"
            ? "folded"
            : String(await width(page, name));
      }
      return out;
    };
    for (const w of [480, 800, 480]) {
      await page.setViewportSize({ width: w, height: 600 });
      await settle(page);
      await page.waitForTimeout(400);
    }
    // One folds; the other stays at least as wide as the person left it.
    const narrow = await state();
    await page.screenshot({
      path: testInfo.outputPath("narrow-one-folded.png"),
    });
    const folded = sides.filter((s) => narrow[s] === "folded");
    expect(folded, JSON.stringify({ before, narrow })).toHaveLength(1);
    const kept = sides.find((s) => s !== folded[0]) ?? "Hylla";
    expect(
      Number(narrow[kept]),
      JSON.stringify({ before, narrow }),
    ).toBeGreaterThanOrEqual(before[kept]);
    // The folded one opens on a press, still too narrow for both: the other
    // folds to give it the room.
    if (folded[0] === "Hylla") await unfold.click();
    else await page.getByRole("button", { name: "Toggle sidebar" }).click();
    await settle(page);
    await page.waitForTimeout(400);
    const pressed = await state();
    expect(pressed[kept], JSON.stringify(pressed)).toBe("folded");
    expect(
      Number(pressed[folded[0]]),
      JSON.stringify(pressed),
    ).toBeGreaterThanOrEqual(before[folded[0]]);
    await page.setViewportSize({ width: 800, height: 600 });
    await settle(page);
    await page.waitForTimeout(600);
    expect(await state()).toEqual({
      Workspace: String(before.Workspace),
      Hylla: String(before.Hylla),
    });
  });
});
