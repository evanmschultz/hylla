import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, type TestInfo, test } from "@playwright/test";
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
      await expect(menu.getByRole("menuitem", { name: /New tab/ })).toBeVisible();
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
