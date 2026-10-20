import type { Page } from "@playwright/test";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";
import { moveViewToSidebar, pressViewAction } from "./view-dock";

/**
 * NO "ResizeObserver loop completed with undelivered notifications". The
 * browser reports it when something a size watcher does changes the size of
 * what it watches again in the same frame: a layout that settles a frame late
 * and flickers in between. It reaches the page as a window `error` event and
 * never as a page error, so it is caught here at the window.
 *
 * Each watcher is wrapped as the page loads, so a failure names the watchers
 * that ran in the frame before the report, the elements they watched, and
 * what each callback (and the render it queued) resized.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";

test.skip(
  ({ viewport }) => viewport?.width !== 1280,
  "moves views and narrows the window from 1280: the desktop projects run it",
);

/** Installs the window catch and the watcher log before any app code runs. */
async function watchLoops(page: Page): Promise<void> {
  await page.addInitScript(() => {
    type Ran = { at: number; made: string; watched: string[] };
    const w = window as unknown as {
      __loops: { at: number; ran: Ran[] }[];
      __ran: Ran[];
    };
    w.__loops = [];
    w.__ran = [];
    const name = (el: Element): string => {
      const h = el as HTMLElement;
      const bits = [
        el.tagName.toLowerCase(),
        h.id ? `#${h.id}` : "",
        ...Object.keys(h.dataset ?? {}).map((k) => `[data-${k}]`),
        typeof h.className === "string"
          ? `.${h.className.split(/\s+/).slice(0, 3).join(".")}`
          : "",
      ];
      return bits.join("");
    };
    const Native = window.ResizeObserver;
    // Every element any watcher watches, and its size as last measured, so
    // a callback that resizes one is named with it.
    const watchedAll = new Set<Element>();
    const sizeOf = (el: Element) => {
      const r = el.getBoundingClientRect();
      return `${Math.round(r.width * 10) / 10}x${Math.round(r.height * 10) / 10}`;
    };
    const lastSize = new Map<Element, string>();
    // Elements a watcher starts watching while some watcher's callback runs:
    // a new watch is a size not yet reported, delivered in the same frame.
    let inCallback = false;
    const during: string[] = [];
    window.ResizeObserver = class extends Native {
      constructor(callback: ResizeObserverCallback) {
        const made = (new Error().stack ?? "")
          .split("\n")
          .slice(2, 4)
          .map((l) => l.trim())
          .join(" < ");
        super((entries, observer) => {
          for (const el of watchedAll) lastSize.set(el, sizeOf(el));
          during.length = 0;
          inCallback = true;
          try {
            callback(entries, observer);
          } finally {
            inCallback = false;
          }
          const resized: string[] = [];
          for (const el of watchedAll) {
            const now = sizeOf(el);
            if (lastSize.get(el) !== now)
              resized.push(`${name(el)} ${lastSize.get(el)} -> ${now}`);
          }
          const ran: Ran = {
            at: performance.now(),
            made,
            watched: [
              ...entries.map((e) => name(e.target)),
              ...resized.map((r) => `RESIZED ${r}`),
              ...during.map((d) => `OBSERVED-DURING ${d}`),
            ],
          };
          w.__ran.push(ran);
          if (w.__ran.length > 40) w.__ran.shift();
          // What the callback queued runs before the next watcher: a render
          // it scheduled as a microtask resizes there.
          const before = new Map(
            [...watchedAll].map((el) => [el, sizeOf(el)] as const),
          );
          queueMicrotask(() => {
            for (const el of watchedAll) {
              const now = sizeOf(el);
              if (before.get(el) !== now)
                ran.watched.push(
                  `RESIZED-AFTER ${name(el)} ${before.get(el)} -> ${now}`,
                );
            }
          });
        });
      }
      observe(target: Element, options?: ResizeObserverOptions) {
        watchedAll.add(target);
        if (inCallback)
          during.push(
            `${name(target)} by ${(new Error().stack ?? "").split("\n").slice(2, 5).join(" < ")}`,
          );
        super.observe(target, options);
      }
    };
    // The outer row's panels each frame they change, so a failure shows how
    // the row reached the size that looped.
    const rows: string[] = [];
    (window as unknown as { __rows: string[] }).__rows = rows;
    let lastRow = "";
    const sample = () => {
      const group = document.querySelector("[data-group]");
      if (group) {
        const row = `${window.innerWidth}: ${[...group.children]
          .filter((c) => c.hasAttribute("data-panel"))
          .map((c) => `${c.id}=${Math.round(c.getBoundingClientRect().width)}`)
          .join(" ")}`;
        if (row !== lastRow) {
          rows.push(`${Math.round(performance.now())} ${row}`);
          if (rows.length > 60) rows.shift();
          lastRow = row;
        }
      }
      requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
    window.addEventListener("error", (e) => {
      if (!/ResizeObserver loop/.test(e.message)) return;
      const now = performance.now();
      w.__loops.push({
        at: now,
        ran: w.__ran.filter((r) => now - r.at < 50),
      });
    });
  });
}

async function loops(page: Page): Promise<string> {
  return page.evaluate(() =>
    JSON.stringify(
      (window as unknown as { __loops: unknown[] }).__loops,
      null,
      1,
    ),
  );
}

const frames = (page: Page) =>
  page.evaluate(
    () =>
      new Promise((r) =>
        requestAnimationFrame(() => requestAnimationFrame(() => r(null))),
      ),
  );

test("moving views, resizing the window and opening a card never loop a size watcher", async ({
  page,
}) => {
  test.setTimeout(180_000);
  await watchLoops(page);
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
  });
  await page.goto(FIRST_SCREEN);
  const hylla = page.getByRole("complementary", { name: "Hylla" });
  await expect(hylla).toBeVisible();
  const unfold = hylla.getByRole("button", { name: "Show Hylla" });
  if (await unfold.isVisible()) await unfold.click();
  const rail = hylla.getByRole("toolbar", { name: "Hylla panels" });
  await rail.getByRole("button", { name: "Board" }).click();
  const side = page.locator('aside [data-feature-surface="kanban"]');
  await expect(side.getByTestId("kanban-board")).toBeVisible({
    timeout: 60_000,
  });
  const steps: string[] = [];
  const step = async (what: string, run: () => Promise<void>) => {
    await run();
    await frames(page);
    await page.waitForTimeout(150);
    steps.push(`${what}: ${await loops(page)}`);
  };

  // A card in the narrow sidebar: its bar, its header opened and closed.
  await step("open a card in the sidebar", async () => {
    await side.locator("[data-board-card-id]").first().click();
    await expect(side.getByTestId("kanban-card-detail")).toBeVisible();
  });
  await step("open its header", async () => {
    await side.getByTestId("kanban-card-head-toggle").click();
  });
  await step("close its header", async () => {
    await side.getByTestId("kanban-card-head-toggle").click();
  });
  await step("back to the board", async () => {
    await side.getByTestId("kanban-card-back").click();
  });
  // The board beside the tabs, minimized, restored and back.
  await step("expand the board", async () => {
    await side.getByRole("button", { name: "Expand board" }).click();
    await expect(page.locator('[data-main-view="board"]')).toBeVisible();
  });
  const main = page.locator('[data-main-view="board"]');
  await step("minimize it", async () => {
    await pressViewAction(page, main, "board", "Minimize");
  });
  await step("show it again", async () => {
    await page.getByRole("button", { name: "Show board" }).click();
  });
  await step("move it back to the sidebar", async () => {
    await moveViewToSidebar(page, main, "board");
    await expect(side.getByTestId("kanban-board")).toBeVisible();
  });
  // The window narrowed and widened, one size at a time and fast.
  for (const width of [1000, 700, 1280]) {
    await step(`window ${width}`, async () => {
      await page.setViewportSize({ width, height: 800 });
    });
  }
  await step("window shaken", async () => {
    for (const width of [900, 640, 1300, 760, 1280])
      await page.setViewportSize({ width, height: 800 });
  });

  const caught = await loops(page);
  const rows = await page.evaluate(() =>
    (window as unknown as { __rows: string[] }).__rows.join("\n"),
  );
  expect(
    caught,
    `every step:\n${steps.join("\n")}\nthe row, as it changed:\n${rows}`,
  ).toBe("[]");
});
