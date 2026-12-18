import type { Locator, Page, Route, TestInfo } from "@playwright/test";
import { assertClean, scanWithTargets } from "./a11y-scan";
import { collectConsoleErrors, collectPageErrors } from "./console-collectors";
import { pressTab } from "./focus-tab";
import { picture } from "./picture";
import { expect, test } from "./strict-page";

/**
 * The standalone board loads its page as a lazy module. A fetch of that
 * module that fails once is tried again by itself, so the board still shows.
 * A fetch that keeps failing shows "Board failed to load" as an alert with a
 * "Try again" button, and the board shows once the module can load again.
 *
 * Runs in Chromium and in WebKit: the fault this guards was seen on WebKit.
 */

const KANBAN_URL = "/kanban.html";

/**
 * The board's page module as the Vite dev server serves it: the lazy
 * `import("./KanbanPage")` in `src/features/kanban/main.tsx` asks for this
 * path, which `tests/global-setup.ts` also warms. A query (Vite's `?t=`) may
 * follow it.
 */
const PAGE_MODULE = /\/src\/features\/kanban\/KanbanPage\.tsx(\?|$)/;

/** What the boundary says when the board's page did not load. */
const FAILED = /failed to load/;

/** A full press target off the phone build: the button's `h-9`. */
const MIN_TARGET_PX = 36;

/** The board's own end state: its columns, or its empty state. */
function boardShown(page: Page): Locator {
  return page.getByTestId("kanban-board").or(page.getByTestId("kanban-empty"));
}

function loadFailed(page: Page): Locator {
  return page.getByRole("alert").filter({ hasText: FAILED });
}

const literal = (text: string): string =>
  text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Attaches what the engine logged, so a reader sees what was let pass. */
async function attachJson(
  info: TestInfo,
  name: string,
  body: unknown,
): Promise<void> {
  await info.attach(name, {
    body: JSON.stringify(body, null, 2),
    contentType: "application/json",
  });
}

test.describe("the standalone board page that fails to load", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("one failed fetch of the page module recovers by itself", async ({
    page,
    browserErrors,
  }, info) => {
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
    let requests = 0;
    await page.route(PAGE_MODULE, async (route: Route) => {
      requests += 1;
      if (requests === 1) await route.abort();
      else await route.continue();
    });

    await page.goto(KANBAN_URL);
    await expect(boardShown(page)).toBeVisible({ timeout: 30_000 });
    await expect(loadFailed(page)).toHaveCount(0);
    expect(requests, "the page module was fetched again").toBeGreaterThan(1);

    // The engine may log the aborted fetch as a console error; that is the
    // failure this case makes, not a fault of the page. It is attached, and
    // only an uncaught error or the boundary's crash line fails the case.
    await attachJson(info, "console-errors", consoleErrors);
    await attachJson(info, "page-errors", pageErrors);
    expect(pageErrors, "uncaught page errors").toEqual([]);
    expect(
      consoleErrors.filter((e) => e.includes("route crashed")),
      "the boundary caught a crash",
    ).toEqual([]);
    for (const e of consoleErrors)
      browserErrors.expect(new RegExp(`^${literal(e)}$`));
  });

  for (const scheme of ["light", "dark"] as const)
    test(`every fetch fails: the alert, then Try again shows the board, ${scheme}`, async ({
      page,
      browserErrors,
    }, info) => {
      test.setTimeout(120_000);
      const pageErrors = collectPageErrors(page);
      const consoleErrors = collectConsoleErrors(page);
      // This case breaks the page on purpose: the engine's fetch failures,
      // the boundary's crash line and React's report of the caught error are
      // all console errors it provokes. They are attached; an uncaught page
      // error still fails it below.
      browserErrors.expect(/.*/);
      await page.emulateMedia({ colorScheme: scheme });
      let requests = 0;
      const abortAll = async (route: Route) => {
        requests += 1;
        await route.abort();
      };
      await page.route(PAGE_MODULE, abortAll);

      const firstFetch = page.waitForRequest(PAGE_MODULE, { timeout: 30_000 });
      await page.goto(KANBAN_URL);
      await firstFetch;
      // Three tries with 300 ms and 1000 ms between them.
      const alert = loadFailed(page);
      await expect(alert).toBeVisible({ timeout: 5_000 });
      expect(
        requests,
        "the page module was tried more than once",
      ).toBeGreaterThan(1);
      await expect(boardShown(page)).toHaveCount(0);

      const tryAgain = alert.getByRole("button", { name: "Try again" });
      await expect(tryAgain).toBeVisible();
      await expect(tryAgain).toBeEnabled();
      // The boundary gives the button focus when the failed page left focus
      // nowhere; otherwise Tab must reach it.
      let focusBy = "given";
      if (!(await tryAgain.evaluate((el) => el === document.activeElement))) {
        focusBy = "tab";
        for (let i = 0; i < 5; i++) {
          await pressTab(page);
          if (await tryAgain.evaluate((el) => el === document.activeElement))
            break;
        }
      }
      await expect(tryAgain).toBeFocused();
      await info.attach("focus", { body: focusBy, contentType: "text/plain" });

      // This stack is not a phone build (`isPhoneBuild()` is false off
      // `--mode mobile`), so the button is the default 36 px, not the 44 px
      // touch size.
      const box = await tryAgain.boundingBox();
      if (box === null) throw new Error("Try again is not drawn");
      expect(box.height).toBeGreaterThanOrEqual(MIN_TARGET_PX - 0.5);

      const height = page.viewportSize()?.height ?? 800;
      for (const width of [390, 1280]) {
        await page.setViewportSize({ width, height });
        await expect(tryAgain).toBeInViewport();
        await picture(page, info, `load-failed-${width}-${scheme}`);
      }
      const { violations, unjudged } = await scanWithTargets(
        page,
        '[role="alert"]',
      );
      assertClean(violations, `load-failed alert, ${scheme}`);
      expect(unjudged, "contrast axe could not judge").toEqual([]);

      // The module can load again.
      await page.unroute(PAGE_MODULE, abortAll);
      await tryAgain.click();
      await expect(alert).toHaveCount(0);
      // Some engines keep a module whose fetch failed as failed, so the
      // in-place try fails again and the alert comes back. The second press
      // reloads the window, which always starts clean.
      let path = "in place";
      await expect(boardShown(page).or(alert)).toBeVisible({ timeout: 30_000 });
      if (await alert.isVisible()) {
        path = "reload";
        await alert.getByRole("button", { name: "Try again" }).click();
      }
      await expect(boardShown(page)).toBeVisible({ timeout: 30_000 });
      await expect(loadFailed(page)).toHaveCount(0);
      await info.attach("recovery-path", {
        body: path,
        contentType: "text/plain",
      });

      await attachJson(info, "console-errors", consoleErrors);
      await attachJson(info, "page-errors", pageErrors);
      expect(pageErrors, "uncaught page errors").toEqual([]);
    });
});
