import { writeFileSync } from "node:fs";
import type { Page } from "@playwright/test";
import { LEGACY_SIDEBAR_LAYOUT_KEY } from "../../src/modules/sidebar/layout";
import { collectConsoleWarnings } from "./console-collectors";
import { expect, test } from "./strict-page";
import { installTauriShellBridge, savedLayout } from "./tauri-shell-bridge";

/**
 * TWO SIDEBARS, AND BOTH ARE DECLARED.
 *
 * The claim under test is not "two asides render" — it is that NOTHING in the
 * code decides which side each sits on or which panels it holds. So every
 * assertion here is made TWICE: once on the seeded default, once on a
 * declaration that contradicts it. A compiled layout passes the first and
 * fails the second.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const LAYOUT_KEY = LEGACY_SIDEBAR_LAYOUT_KEY;

async function openShell(page: Page): Promise<void> {
  await installTauriShellBridge(page, BACKEND, {});
  await page.goto("/", { waitUntil: "load" });
  await expect(
    page.getByRole("complementary", { name: "Workspace" }),
  ).toBeVisible();
}

/** Declares a layout BEFORE the app boots, the way a stored preference would. */
async function declare(page: Page, layout: unknown): Promise<void> {
  await page.addInitScript(
    ([key, value]) => {
      window.localStorage.setItem(key as string, JSON.stringify(value));
    },
    [LAYOUT_KEY, layout] as const,
  );
}

/** Left-to-right order of the two sidebars, by accessible name. */
async function sidebarOrder(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll("aside[data-sidebar-group]"))
      .map((el) => ({
        name: el.getAttribute("data-sidebar-group") ?? "",
        x: el.getBoundingClientRect().left,
      }))
      .sort((a, b) => a.x - b.x)
      .map((s) => s.name),
  );
}

test.describe("two sidebars", () => {
  test("an open sidebar keeps its contents at rounded minimum widths after drag and keys", async ({
    page,
  }) => {
    await openShell(page);
    const aside = page.getByRole("complementary", { name: "Workspace" });
    await page
      .getByRole("toolbar", { name: "Workspace panels" })
      .getByRole("button", { name: "Terminals" })
      .click();
    const handle = page.locator('[data-slot="resizable-handle"]').first();
    const readableShell = async (step: string) => {
      const row = aside
        .getByRole("listitem")
        .filter({
          has: page.getByRole("button", { name: "shell", exact: true }),
        })
        .first();
      await expect(row, step).toBeVisible();
      const name = row.getByRole("button", { name: "shell", exact: true });
      await expect(name, step).toHaveText("shell");
      await expect
        .poll(
          () =>
            name.evaluate((element) => {
              const box = element.getBoundingClientRect();
              const sidebar = element.closest("aside")!.getBoundingClientRect();
              const range = document.createRange();
              range.selectNodeContents(element);
              const text = range.getBoundingClientRect();
              const style = getComputedStyle(element);
              return (
                box.width > 0 &&
                box.height > 0 &&
                text.width > 0 &&
                text.height > 0 &&
                text.left >= Math.max(0, sidebar.left) &&
                text.right <= Math.min(innerWidth, sidebar.right) &&
                text.top >= Math.max(0, sidebar.top) &&
                text.bottom <= Math.min(innerHeight, sidebar.bottom) &&
                style.visibility === "visible" &&
                style.opacity !== "0"
              );
            }),
          { message: step },
        )
        .toBe(true);
    };
    await readableShell("the shell is readable before resizing");
    for (const width of [998, 999, 1001, 1280]) {
      await page.setViewportSize({ width, height: 800 });
      await handle.hover();
      const start = await handle.boundingBox();
      const panel = await aside.boundingBox();
      if (!start || !panel)
        throw new Error("the open sidebar has no resize handle");
      const y = start.y + start.height / 2;
      await page.mouse.down();
      await page.mouse.move(start.x + start.width / 2 + 300 - panel.width, y, {
        steps: 4,
      });
      await page.mouse.up();
      await handle.hover();
      const wide = await handle.boundingBox();
      const drawn = await aside.boundingBox();
      if (!wide || !drawn) throw new Error("the widened sidebar is not drawn");
      await page.mouse.down();
      await page.mouse.move(wide.x + wide.width / 2 + 220 - drawn.width, y, {
        steps: 4,
      });
      await page.mouse.up();
      await readableShell(`shell contents after drag at ${width}px`);
      await expect
        .poll(async () => Math.round((await aside.boundingBox())?.width ?? 0))
        .toBe(220);
      await handle.focus();
      await page.keyboard.press("ArrowRight");
      await page.keyboard.press("ArrowLeft");
      await readableShell(`shell contents after keys at ${width}px`);
      await expect
        .poll(async () => Math.round((await aside.boundingBox())?.width ?? 0))
        .toBe(220);
      await page.reload();
      await readableShell(`shell contents after reload at ${width}px`);
      await expect
        .poll(async () => Math.round((await aside.boundingBox())?.width ?? 0))
        .toBe(220);
    }
  });

  test("reload keeps the final width while its quiet-period timer is held", async ({
    page,
  }) => {
    // The row must have room for the saved 300 px baseline.
    await page.setViewportSize({ width: 998, height: 800 });
    await openShell(page);
    const aside = page.getByRole("complementary", { name: "Workspace" });
    const handle = page.locator('[data-slot="resizable-handle"]').first();
    const dragTo = async (width: number) => {
      await handle.hover();
      const start = await handle.boundingBox();
      const panel = await aside.boundingBox();
      if (!start || !panel) throw new Error("the sidebar has no resize handle");
      await page.mouse.down();
      await page.mouse.move(
        start.x + start.width / 2 + width - panel.width,
        start.y + start.height / 2,
        { steps: 4 },
      );
      await page.mouse.up();
      await expect
        .poll(async () => Math.round((await aside.boundingBox())?.width ?? 0))
        .toBe(width);
    };
    const savedWidth = async () =>
      ((await savedLayout(page)) as { sizes?: { primary?: number } } | null)
        ?.sizes?.primary;

    await dragTo(300);
    await expect.poll(savedWidth).toBe(300);
    await page.evaluate(() => {
      const realSetTimeout = window.setTimeout.bind(window);
      const held: number[] = [];
      Object.assign(window, { __heldLayoutTimers: held });
      window.setTimeout = ((
        handler: TimerHandler,
        delay?: number,
        ...args: unknown[]
      ) => {
        if (delay === 300) {
          // Allocate a cancellable id without scheduling the save callback.
          const id = realSetTimeout(() => {}, 0);
          held.push(id);
          return id;
        }
        return realSetTimeout(handler, delay, ...args);
      }) as typeof window.setTimeout;
    });
    await dragTo(220);
    await handle.focus();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowLeft");
    await expect
      .poll(async () => Math.round((await aside.boundingBox())?.width ?? 0))
      .toBe(220);
    expect(
      await page.evaluate(
        () =>
          (window as unknown as { __heldLayoutTimers: number[] })
            .__heldLayoutTimers.length,
      ),
    ).toBeGreaterThan(0);
    expect(await savedWidth()).toBe(300);

    await page.reload();
    await expect
      .poll(async () => Math.round((await aside.boundingBox())?.width ?? 0))
      .toBe(220);
    expect(await savedWidth()).toBe(220);
  });

  /** Capture FIRST, so the picture survives whatever the assertions say. */
  test("look at the shell", async ({ page }, testInfo) => {
    await openShell(page);
    // Written to a path, not only attached: a passing test's attachment does
    // not reach disk under the list reporter, and an unread screenshot is not
    // evidence (RULE ZERO §3).
    await page.screenshot({
      path: testInfo.outputPath(`sidebars-${testInfo.project.name}.png`),
    });
    expect(await sidebarOrder(page)).toEqual(["Workspace", "Hylla"]);
  });

  test("the default declaration puts Workspace left and Hylla right", async ({
    page,
  }, testInfo) => {
    // Below 1024 the second sidebar starts folded to its edge, so its rail is
    // deliberately absent and this claim is about the wide layout.
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "both rails need a window at least 1024 wide (BOTH_SIDEBARS_QUERY)",
    );
    await openShell(page);

    await expect(
      page.getByRole("complementary", { name: "Hylla" }),
    ).toBeVisible();
    expect(await sidebarOrder(page)).toEqual(["Workspace", "Hylla"]);

    // Each rail names its own sidebar, so two rails are not one surface.
    await expect(
      page.getByRole("toolbar", { name: "Workspace panels" }),
    ).toBeVisible();
    await expect(
      page.getByRole("toolbar", { name: "Hylla panels" }),
    ).toBeVisible();
  });

  test("a declared right-hand Workspace swaps the sides", async ({ page }) => {
    await declare(page, { primarySide: "right" });
    await openShell(page);
    expect(await sidebarOrder(page)).toEqual(["Hylla", "Workspace"]);
  });

  test("a declared move puts Graph in the Workspace sidebar", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name === "mobile-375x667",
      "the Hylla rail is folded below 1024, so 'not in it' proves nothing there",
    );
    await declare(page, {
      groups: {
        primary: ["explorer", "graph", "source-control"],
        secondary: ["board"],
      },
      active: { primary: "graph", secondary: "board" },
    });
    await openShell(page);

    const workspaceRail = page.getByRole("toolbar", {
      name: "Workspace panels",
    });
    await expect(
      workspaceRail.getByRole("button", { name: "Graph" }),
    ).toBeVisible();
    await expect(
      page
        .getByRole("toolbar", { name: "Hylla panels" })
        .getByRole("button", { name: "Graph" }),
    ).toHaveCount(0);
  });

  test("a declared id no panel answers is dropped, not fatal", async ({
    page,
  }) => {
    const warnings = collectConsoleWarnings(page);
    await declare(page, {
      groups: {
        primary: ["explorer", "a-panel-that-left"],
        secondary: ["graph"],
      },
    });
    await openShell(page);

    await expect(
      page.getByRole("complementary", { name: "Hylla" }),
    ).toBeVisible();
    expect(
      warnings.filter((w) => w.includes("a-panel-that-left")),
      `expected a dropped-id warning, saw:\n${warnings.join("\n")}`,
    ).not.toHaveLength(0);
  });

  /**
   * THE PANEL BUTTONS SIT ON ONE LINE, and a sidebar narrowed past what their
   * words need shows icons alone, each still named, with its name in a
   * tooltip. Swept by dragging the real handle, down and back up, with the
   * shipped panels and with three declared into one sidebar; the widths at
   * which the words drop and return are written beside the screenshots.
   */
  for (const [label, declaration] of [
    ["shipped", null],
    [
      "three-in-one",
      {
        groups: {
          primary: ["explorer", "source-control", "graph"],
          secondary: ["board"],
        },
        active: { primary: "explorer", secondary: "board" },
      },
    ],
  ] as const) {
    test(`the rail stays on one line and drops its words when narrow (${label})`, async ({
      page,
    }, testInfo) => {
      test.skip(
        testInfo.project.name !== "desktop-1280x800",
        "one wide window drags the sidebar through its whole range",
      );
      if (declaration) await declare(page, declaration);
      await openShell(page);
      await page.evaluate(() => document.fonts.ready);
      const aside = page.getByRole("complementary", { name: "Workspace" });
      const rail = page.getByRole("toolbar", { name: "Workspace panels" });
      const handle = page.locator('[data-slot="resizable-handle"]').first();

      const read = () =>
        rail.evaluate((row) => {
          const side = row.closest("aside")?.getBoundingClientRect();
          const edge = row.getBoundingClientRect();
          const buttons = [...row.querySelectorAll("button")];
          const tops = new Set(
            buttons.map((b) => Math.round(b.getBoundingClientRect().top)),
          );
          return {
            width: Math.round(side?.width ?? 0),
            labels: row.getAttribute("data-labels"),
            lines: tops.size,
            inside: buttons.every(
              (b) => b.getBoundingClientRect().right <= edge.right + 0.5,
            ),
            names: buttons.map((b) => b.getAttribute("aria-label")),
            words: buttons.map((b) => b.textContent?.trim() ?? ""),
          };
        });

      // The boot's layout passes can still move the handle after the shell
      // shows: a box read before them puts the press beside the handle, the
      // drag never takes, and the sweep reads one width throughout. `hover`
      // waits for the handle to hold still, and presses where it is then.
      await handle.hover();
      const box = await handle.boundingBox();
      if (!box) throw new Error("the Workspace sidebar has no handle");
      const y = box.y + box.height / 2;
      await page.mouse.down();
      const sweep: Awaited<ReturnType<typeof read>>[] = [];
      const xs = [
        ...Array.from({ length: 28 }, (_, i) => 500 - i * 10),
        ...Array.from({ length: 28 }, (_, i) => 230 + i * 10),
      ];
      for (const x of xs) {
        await page.mouse.move(x, y, { steps: 2 });
        // A frame for the observer to measure and React to redraw.
        await page.evaluate(
          () => new Promise((r) => requestAnimationFrame(() => r(null))),
        );
        await page.evaluate(
          () => new Promise((r) => requestAnimationFrame(() => r(null))),
        );
        sweep.push(await read());
      }
      await page.mouse.up();
      // A drag that never took the handle proves nothing about the rail.
      expect(
        Math.max(...sweep.map((s) => s.width)) -
          Math.min(...sweep.map((s) => s.width)),
        "the drag never moved the sidebar",
      ).toBeGreaterThan(100);

      const dropAt = sweep.find((s, i) => i > 0 && s.labels === "hidden");
      const back = sweep.findLast((s) => s.labels === "hidden");
      const widths = {
        min: Math.min(...sweep.map((s) => s.width)),
        max: Math.max(...sweep.map((s) => s.width)),
        wordsDropAtOrBelow: dropAt?.width ?? null,
        wordsReturnAbove: dropAt ? (back?.width ?? null) : null,
      };
      await testInfo.attach(`rail-widths-${label}.json`, {
        body: JSON.stringify({ widths, sweep }, null, 2),
        contentType: "application/json",
      });
      writeFileSync(
        testInfo.outputPath(`rail-widths-${label}.json`),
        JSON.stringify({ widths, sweep }, null, 2),
      );

      for (const s of sweep) {
        expect(s.lines, `two lines at ${s.width}px`).toBe(1);
        expect(s.inside, `a button past the edge at ${s.width}px`).toBe(true);
        expect(s.names.every((n) => n && n.length > 0)).toBe(true);
        if (s.labels === "shown") expect(s.words).toEqual(s.names);
        else expect(s.words.every((w) => w === "")).toBe(true);
      }
      // Never a flicker: narrowing, once the words go they stay gone; widening,
      // once they are back they stay back.
      const half = sweep.length / 2;
      const flips = (run: typeof sweep) =>
        run.filter((s, i) => i > 0 && s.labels !== run[i - 1]?.labels).length;
      expect(
        flips(sweep.slice(0, half)),
        "words flickered narrowing",
      ).toBeLessThanOrEqual(1);
      expect(
        flips(sweep.slice(half)),
        "words flickered widening",
      ).toBeLessThanOrEqual(1);
      expect(sweep.at(-1)?.labels).toBe("shown");

      // Three widths, pictured: wide, middle and the narrowest it goes.
      for (const x of [480, 330, 220]) {
        const now = await handle.boundingBox();
        if (!now) throw new Error("the handle went away");
        await page.mouse.move(now.x + now.width / 2, y);
        await page.mouse.down();
        await page.mouse.move(x, y, { steps: 4 });
        await page.mouse.up();
        await page.waitForTimeout(100);
        const at = await read();
        if (at.labels === "hidden") {
          // The name a pointer reads off an icon alone.
          await rail.getByRole("button").first().hover();
          await expect(page.getByRole("tooltip")).toHaveText(at.names[0] ?? "");
        }
        await aside.screenshot({
          path: testInfo.outputPath(`rail-${label}-${at.width}px.png`),
        });
      }
    });
  }

  /**
   * THE RUNNING TERMINALS ARE ONE CLICK AWAY, IN WORDS. The Workspace rail
   * names a Terminals panel beside Files; it lists every terminal tab, and a
   * row goes to that terminal.
   */
  test("the Workspace sidebar lists the terminals and goes to one", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "the docked Workspace rail is the subject; one wide window shows it",
    );
    await openShell(page);
    const rail = page.getByRole("toolbar", { name: "Workspace panels" });
    await rail.getByRole("button", { name: "Terminals" }).click();
    const list = page
      .getByRole("complementary", { name: "Workspace" })
      .getByTestId("sidebar-terminals");
    await expect(
      list.getByRole("heading", { name: "Terminals" }),
    ).toBeVisible();
    const rows = list.locator("li button");
    await expect(rows).toHaveCount(1);

    // A second terminal is a second row, and the new one is the open one.
    await list.getByRole("button", { name: "New terminal" }).click();
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(1)).toHaveAttribute("aria-current", "page");
    await page.screenshot({
      path: testInfo.outputPath("sidebar-terminals.png"),
    });

    await rows.nth(0).click();
    await expect(rows.nth(0)).toHaveAttribute("aria-current", "page");
    await expect(rows.nth(1)).not.toHaveAttribute("aria-current", "page");
  });

  /**
   * PHONE CHROME IS KEYED TO THE BUILD, NEVER TO WIDTH. This runs at every
   * viewport, 375 included: the drawer belongs to the mobile build and a narrow
   * desktop window must keep the docked layout.
   */
  test("a narrow desktop window is still the desktop app", async ({ page }) => {
    await openShell(page);

    await expect(page.getByRole("dialog")).toHaveCount(0);
    expect(await sidebarOrder(page)).toEqual(["Workspace", "Hylla"]);
    const handles = page.locator('[data-slot="resizable-handle"]');
    expect(await handles.count()).toBeGreaterThanOrEqual(2);
  });
});
