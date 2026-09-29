import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import {
  installTauriShellBridge,
  seededStoreWrites,
} from "./tauri-shell-bridge";

/**
 * WHOLE-APP ZOOM, as the header and the zoom card see it.
 *
 * The desktop zooms the way a browser does: the webview's page zoom, which
 * leaves the page `window / zoom` CSS px. A browser tab cannot be page-zoomed
 * from a test, so each case opens the page at the CSS size a real window has
 * at that zoom. The zoom itself is seen in the real app (WebDriver), not here.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** The settings routes every settings view reads on mount. */
const SETTINGS_ROUTES = {
  hylla_shipped_differences: "GET /shipped_differences",
  hylla_shipped_reset: "POST /shipped_reset",
};

/** [window width, zoom]: the default window, and the smallest one (420 px). */
const CASES: [number, number][] = [
  [1280, 1],
  [1280, 1.5],
  [1280, 2],
  [420, 1],
  [420, 1.5],
  [420, 2],
];

/** Each case sets its own viewport, so one project covers them all. */
function desktopOnly(info: TestInfo): void {
  test.skip(
    info.project.name !== "desktop-1280x800",
    "each case sets its own viewport; the desktop project covers them",
  );
}

async function openShell(page: Page, width: number): Promise<void> {
  await page.setViewportSize({ width, height: 400 });
  await installTauriShellBridge(page, BACKEND, {});
  await page.goto("/", { waitUntil: "load" });
  await expect(page.locator("[data-room]")).toBeVisible({ timeout: 30_000 });
}

/** Every header control that is drawn but runs past the header's edges. */
async function clipped(page: Page): Promise<string[]> {
  return page.locator("[data-room]").evaluate((header) => {
    const edge = header.getBoundingClientRect();
    const out: string[] = [];
    for (const b of header.querySelectorAll("button")) {
      const r = b.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) continue;
      if (r.left < edge.left - 0.5 || r.right > edge.right + 0.5) {
        out.push(
          b.getAttribute("aria-label") ?? b.title ?? b.textContent ?? "?",
        );
      }
    }
    if (header.scrollWidth > header.clientWidth + 1) out.push("<row scrolls>");
    return out;
  });
}

for (const [win, zoom] of CASES) {
  const css = Math.round(win / zoom);
  test(`a ${win} px window at ${zoom * 100}% keeps every header control reachable`, async ({
    page,
  }, info) => {
    desktopOnly(info);
    await openShell(page, css);
    await page.screenshot({
      path: info.outputPath(`header-${win}-${zoom * 100}.png`),
      clip: { x: 0, y: 0, width: css, height: 48 },
    });

    expect(await clipped(page)).toEqual([]);
    // Settings and the sidebar never leave the row.
    await expect(page.getByRole("button", { name: "Settings" })).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Toggle sidebar" }),
    ).toBeVisible();

    const room = await page.locator("[data-room]").getAttribute("data-room");
    const more = page.getByRole("button", { name: "More", exact: true });
    if (room === "full") {
      await expect(more).toHaveCount(0);
      await expect(
        page.getByRole("button", { name: "Command palette" }),
      ).toBeVisible();
      return;
    }
    // Whatever left the row is one menu away.
    await more.click();
    const menu = page.getByRole("menu");
    await expect(
      menu.getByRole("menuitem", { name: /Command palette/ }),
    ).toBeVisible();
    await expect(menu.getByRole("menuitem", { name: /Search/ })).toBeVisible();
    if (room === "minimal") {
      await expect(
        menu.getByRole("menuitem", { name: /Spaces and tabs/ }),
      ).toBeVisible();
      await expect(
        menu.getByRole("menuitem", { name: /New tab/ }),
      ).toBeVisible();
    }
    // Inside the window, not off its edge.
    const box = await menu.boundingBox();
    expect(box && box.x >= 0 && box.x + box.width <= css + 0.5).toBe(true);
  });
}

test("the smallest window at 200% hides the tab strip behind More", async ({
  page,
}, info) => {
  desktopOnly(info);
  await openShell(page, 210);
  await expect(page.locator("[data-room]")).toHaveAttribute(
    "data-room",
    "minimal",
  );
  await page.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name: /Command palette/ }).click();
  // The palette opened from the menu is the same palette the key opens.
  await expect(page.getByRole("dialog")).toBeVisible();
});

/**
 * Every control drawn over words that are not its own, and every control that
 * runs past the panel's right edge. Read from what renders: the words' own
 * glyph boxes, so words squeezed out of a column that shrank to nothing are
 * seen where they are drawn, not where their column is.
 */
async function crowded(page: Page): Promise<string[]> {
  return page
    .getByTestId("phone-settings")
    .locator("main")
    .evaluate((main) => {
      const name = (el: Element) =>
        el.getAttribute("aria-label") ??
        el.getAttribute("placeholder") ??
        (el.textContent?.trim().slice(0, 24) || el.tagName.toLowerCase());
      // Laid out is not drawn: a closed <details> still lays out its rows.
      const seen = (el: HTMLElement) =>
        el.closest('[aria-hidden="true"]') === null &&
        el.checkVisibility({
          contentVisibilityAuto: true,
          opacityProperty: true,
          visibilityProperty: true,
        });
      const drawn = (el: HTMLElement) => {
        const r = el.getBoundingClientRect();
        return r.width > 1 && r.height > 1 && seen(el);
      };
      type Box = { left: number; right: number; top: number; bottom: number };
      // What of `r` shows through every box from `from` up that cuts off its
      // overflow: a truncated line lays out whole and is cut at its box, and
      // a list scrolling inside the panel lays out rows that do not show.
      const cuts = (v: string) => v !== "visible";
      const clipped = (r: Box, from: Element | null): Box => {
        // Read field by field: a DOMRect's sides are getters, which a
        // spread does not copy.
        const out = {
          left: r.left,
          right: r.right,
          top: r.top,
          bottom: r.bottom,
        };
        for (let el = from; el && el !== main; el = el.parentElement) {
          const s = getComputedStyle(el);
          const x = cuts(s.overflowX);
          const y = cuts(s.overflowY);
          if (!x && !y) continue;
          const b = el.getBoundingClientRect();
          if (x) {
            out.left = Math.max(out.left, b.left);
            out.right = Math.min(out.right, b.right);
          }
          if (y) {
            out.top = Math.max(out.top, b.top);
            out.bottom = Math.min(out.bottom, b.bottom);
          }
        }
        return out;
      };
      const overlap = (a: Box, b: Box) =>
        Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 &&
        Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1;
      const controls = [
        ...main.querySelectorAll<HTMLElement>(
          'input, textarea, select, button, a[href], [role="switch"], [role="combobox"], [role="slider"]',
        ),
      ]
        .filter(drawn)
        .map((el) => ({
          el,
          at: clipped(el.getBoundingClientRect(), el.parentElement),
        }));
      const out = new Set<string>();
      const edge = main.getBoundingClientRect().right;
      for (const { el } of controls) {
        if (el.getBoundingClientRect().right > edge + 0.5)
          out.add(`${name(el)} runs past the panel's edge`);
      }
      if (main.scrollWidth > main.clientWidth + 1)
        out.add("<the panel scrolls sideways>");
      const range = document.createRange();
      const walker = document.createTreeWalker(main, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        const words = n.textContent?.trim() ?? "";
        if (words === "" || n.parentElement === null) continue;
        range.selectNodeContents(n);
        const laid = [...range.getClientRects()];
        // Only words laid out under a control are worth the clipping walk.
        const under = controls.filter(
          ({ el, at }) => !el.contains(n) && laid.some((r) => overlap(r, at)),
        );
        // Not the words' own box: a column squeezed to nothing still draws
        // its words, over whatever took its room.
        if (under.length === 0 || !seen(n.parentElement)) continue;
        const glyphs = laid.map((r) => clipped(r, n.parentElement));
        for (const { el, at } of under) {
          if (glyphs.some((r) => overlap(r, at)))
            out.add(`${name(el)} covers "${words.slice(0, 30)}"`);
        }
      }
      return [...out];
    });
}

/**
 * The phone zooms by laying its page out `1/zoom` as wide and scaling it up,
 * so a phone at 150% is this page at two thirds of the phone's width. The
 * settings are the phone sheet's own embedded app; rows only the phone build
 * shows are not here, since this page is not that build.
 */
const PHONE_SETTINGS: [string, number, number, number][] = [
  ["iPhone 17 Pro", 402, 874, 1],
  ["iPhone 17 Pro", 402, 874, 1.5],
  ["iPhone SE", 375, 667, 1.5],
  ["iPhone 17 Pro", 402, 874, 2],
];

/** The settings tabs the phone shows that open without a backend of their own. */
const PHONE_TABS = ["general", "editor", "themes", "shortcuts", "about"];

for (const [phone, width, height, zoom] of PHONE_SETTINGS) {
  test(`Settings on an ${phone} at ${zoom * 100}%: no control covers its words or runs off the edge`, async ({
    page,
  }, info) => {
    desktopOnly(info);
    test.setTimeout(120_000);
    const css = {
      width: Math.round(width / zoom),
      height: Math.round(height / zoom),
    };
    await page.setViewportSize(css);
    await installTauriShellBridge(page, BACKEND, SETTINGS_ROUTES, {
      store: "settings",
      entries: [],
    });
    const errors = collectBrowserErrors(page);
    const found: string[] = [];
    for (const tab of PHONE_TABS) {
      await page.goto("/settings.html", { waitUntil: "load" });
      // With the phone's own text floor, as its entry loads it: fields never
      // under 16px, which widens them.
      await page.addScriptTag({
        type: "module",
        content: [
          'import "/src/mobile/phoneInputs.css";',
          'import { mountSettingsSheet } from "/tests/e2e/mount/settingsSheet.tsx";',
          `mountSettingsSheet(${JSON.stringify(tab)});`,
        ].join("\n"),
      });
      const sheet = page.getByTestId("phone-settings");
      await expect
        .poll(
          async () =>
            errors.length > 0
              ? errors.join("\n")
              : await sheet
                  .locator(`[data-settings-tab="${tab}"]`)
                  .getAttribute("aria-selected", { timeout: 1_000 })
                  .catch(() => "not mounted"),
          { timeout: 30_000 },
        )
        .toBe("true");
      await expect(sheet.locator("main [role=tabpanel]")).not.toBeEmpty();
      await expect
        .poll(() =>
          page.evaluate(
            () =>
              getComputedStyle(document.documentElement).touchAction ===
              "manipulation",
          ),
        )
        .toBe(true);
      // Folded sections open, so the rows inside them are measured too.
      await sheet.locator("details").evaluateAll((all) => {
        for (const d of all) (d as HTMLDetailsElement).open = true;
      });
      await page.evaluate(() => document.fonts.ready);
      for (const problem of await crowded(page))
        found.push(`${tab}: ${problem}`);
      await page.screenshot({
        path: info.outputPath(`settings-${tab}-${width}-${zoom * 100}.png`),
      });
      if (tab === "general") {
        await sheet
          .getByText("Font family", { exact: true })
          .scrollIntoViewIfNeeded();
        await page.screenshot({
          path: info.outputPath(`settings-terminal-${width}-${zoom * 100}.png`),
        });
      }
    }
    expect(found).toEqual([]);
  });
}

for (const zoom of [1, 1.5, 2]) {
  test(`the phone's drawer at ${zoom * 100}% keeps every panel's name on the drawer`, async ({
    page,
  }, info) => {
    desktopOnly(info);
    const css = {
      width: Math.round(402 / zoom),
      height: Math.round(874 / zoom),
    };
    await page.setViewportSize(css);
    await installTauriShellBridge(page, BACKEND, SETTINGS_ROUTES, {
      store: "settings",
      entries: [],
    });
    await page.goto("/settings.html?tab=about", { waitUntil: "load" });
    await page.addScriptTag({
      type: "module",
      content:
        'import { mountPhoneDrawer } from "/tests/e2e/mount/phoneDrawer.tsx"; mountPhoneDrawer();',
    });
    const rail = page
      .getByTestId("phone-drawer")
      .getByRole("toolbar", { name: "Sidebar panels" });
    await expect(rail.getByRole("button")).toHaveCount(4, { timeout: 30_000 });
    await page.evaluate(() => document.fonts.ready);

    const off = await rail.evaluate((el) => {
      const edge = el.getBoundingClientRect();
      const out: string[] = [];
      for (const b of el.querySelectorAll("button")) {
        const r = b.getBoundingClientRect();
        const name = b.getAttribute("aria-label") ?? "?";
        if (r.left < edge.left - 0.5 || r.right > edge.right + 0.5)
          out.push(`${name} runs off the drawer`);
        if (b.scrollWidth > b.clientWidth + 1) out.push(`${name} is cut short`);
      }
      if (el.scrollWidth > el.clientWidth + 1) out.push("<the rail scrolls>");
      return out;
    });
    await page.screenshot({
      path: info.outputPath(`phone-drawer-${zoom * 100}.png`),
    });
    expect(off).toEqual([]);
    // Every name is still one tap away, however the rail wrapped.
    await rail.getByRole("button", { name: "Board" }).click();
    await expect(rail.getByRole("button", { name: "Board" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });
}

test.describe("the zoom card in Settings", () => {
  async function openGeneral(page: Page): Promise<void> {
    await installTauriShellBridge(page, BACKEND, SETTINGS_ROUTES, {
      store: "settings",
      entries: [],
    });
    // After the bridge's own invoke: records what the page asks its webview,
    // and hands an emitted event to this window's own listeners, as Tauri
    // does. A saved setting reaches the page only through that event.
    await page.addInitScript(() => {
      type Args = Record<string, unknown>;
      const w = window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (c: string, a: Args) => unknown;
          runCallback: (id: number, data: unknown) => void;
        };
        __zoomCalls: unknown[];
      };
      w.__zoomCalls = [];
      const listeners = new Map<string, number[]>();
      let next = 1;
      const inner = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = (cmd, args) => {
        if (cmd === "plugin:webview|set_webview_zoom") w.__zoomCalls.push(args);
        if (cmd === "plugin:event|listen") {
          const event = String(args.event);
          listeners.set(event, [
            ...(listeners.get(event) ?? []),
            args.handler as number,
          ]);
          return Promise.resolve(next++);
        }
        if (cmd === "plugin:event|emit") {
          const event = String(args.event);
          for (const handler of listeners.get(event) ?? []) {
            w.__TAURI_INTERNALS__.runCallback(handler, {
              event,
              id: 0,
              payload: args.payload,
            });
          }
          return Promise.resolve(null);
        }
        return inner(cmd, args);
      };
    });
    await page.goto("/settings.html?tab=general", { waitUntil: "load" });
    await expect(page.getByTestId("zoom-percent")).toBeVisible({
      timeout: 30_000,
    });
  }

  async function zoomCalls(page: Page): Promise<number[]> {
    return page.evaluate(() =>
      (
        window as unknown as { __zoomCalls: { value: number }[] }
      ).__zoomCalls.map((a) => a.value),
    );
  }

  test("Bigger, Smaller and Reset zoom the window and say so", async ({
    page,
  }, info) => {
    desktopOnly(info);
    await openGeneral(page);
    const percent = page.getByTestId("zoom-percent");
    await expect(percent).toHaveText("100%");
    // At 100% there is nothing to reset: it says so without taking focus away.
    await expect(
      page.getByRole("button", { name: "Reset to 100%" }),
    ).toHaveAttribute("aria-disabled", "true");

    await page.getByRole("button", { name: "Bigger" }).click();
    await expect(percent).toHaveText("110%");
    await expect.poll(() => zoomCalls(page)).toContain(1.1);
    // Saved where the next launch reads it.
    expect(await seededStoreWrites(page)).toContainEqual({
      key: "zoomLevel",
      value: 1.1,
    });

    await page.getByRole("button", { name: "Smaller" }).click();
    await page.getByRole("button", { name: "Smaller" }).click();
    await expect(percent).toHaveText("90%");
    await expect.poll(() => zoomCalls(page)).toContain(0.9);

    await page.getByRole("button", { name: "Reset to 100%" }).click();
    await expect(percent).toHaveText("100%");

    const slider = page.getByRole("slider", { name: "Zoom" });
    await expect(slider).toHaveAttribute("aria-valuetext", "100%");
    await slider.focus();
    await page.keyboard.press("ArrowRight");
    await expect(percent).toHaveText("105%");

    await page.getByTestId("zoom-percent").scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("zoom-card.png") });
  });

  test("the zoom card passes axe in both themes", async ({ page }, info) => {
    desktopOnly(info);
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await openGeneral(page);
      const { violations } = await new AxeBuilder({ page })
        .include('[data-testid="zoom-percent"]')
        .include('[role="slider"]')
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(
        violations.map((v) => `${v.id}: ${v.nodes.length}`),
        scheme,
      ).toEqual([]);
    }
  });
});
