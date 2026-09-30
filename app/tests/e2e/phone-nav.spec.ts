import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { installTauriShellBridge } from "./tauri-shell-bridge";

/**
 * THE PHONE'S WAY AROUND: the board, the terminals, the graph and the sidebar
 * are each one tap from any screen, named in words, finger-sized, reached in
 * a sensible keyboard order, and clean under axe — at 100%, 150% and 200%.
 *
 * The phone build's own page needs a paired desktop, so this mounts the same
 * header and the same `PhoneNav` the phone build draws (`mount/phoneNav.tsx`)
 * on a page Vite serves, and drives them in Chromium and WebKit. What the phone itself shows is seen on the simulator; this is
 * the gate that keeps it true.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
/** An iPhone 17 Pro's screen, in points. */
const PHONE = { width: 402, height: 874 };
const AREAS = ["Board", "Terminals", "Graph", "Sidebar"] as const;

function oneProjectPerEngine(info: TestInfo): void {
  test.skip(
    !["desktop-1280x800", "webkit-1280x800"].includes(info.project.name),
    "each case sets its own viewport; one project per engine covers them",
  );
}

async function mount(page: Page, zoom: number): Promise<void> {
  // The phone lays its page out 1/zoom as wide and scales it up.
  await page.setViewportSize({
    width: Math.round(PHONE.width / zoom),
    height: Math.round(PHONE.height / zoom),
  });
  // The settings page the chrome mounts on reads these on mount.
  await installTauriShellBridge(page, BACKEND, {
    hylla_shipped_differences: "GET /shipped_differences",
    hylla_shipped_reset: "POST /shipped_reset",
  });
  await page.goto("/settings.html?tab=about", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountPhoneNav } from "/tests/e2e/mount/phoneNav.tsx"; mountPhoneNav();',
  });
  await expect(page.getByTestId("phone-chrome")).toBeVisible({
    timeout: 30_000,
  });
  await page.evaluate(() => document.fonts.ready);
}

const routes = (page: Page) =>
  page.evaluate(
    () => (window as unknown as { __phoneNav: string[] }).__phoneNav,
  );

for (const zoom of [1, 1.5, 2]) {
  test.describe(`the phone's navigation at ${zoom * 100}%`, () => {
    // WebKit alone spends ~25 s of the 30 s default mounting under a loaded
    // host; the steps themselves are short.
    test.describe.configure({ timeout: 90_000 });

    test("every main area is on screen, named, and one tap away", async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      const errors = collectBrowserErrors(page);
      await mount(page, zoom);
      const bar = page.getByRole("navigation", { name: "Main" });

      // On screen with nothing opened first: no drawer, no menu, no sheet.
      for (const name of AREAS) {
        await expect(
          bar.getByRole("button", { name, exact: true }),
        ).toBeVisible();
      }

      // Finger-sized, whole, and inside the screen.
      const problems = await bar.evaluate((nav) => {
        const out: string[] = [];
        const screen = document.documentElement.clientWidth;
        for (const b of nav.querySelectorAll("button")) {
          const r = b.getBoundingClientRect();
          const name = b.textContent ?? "?";
          if (r.width < 44 || r.height < 44)
            out.push(`${name} is ${r.width}x${r.height}, under 44`);
          if (r.left < 0 || r.right > screen + 0.5)
            out.push(`${name} runs off the screen`);
          const hit = document.elementFromPoint(
            r.left + r.width / 2,
            r.top + r.height / 2,
          );
          if (hit === null || !b.contains(hit))
            out.push(`${name} is covered by something else`);
          const label = b.querySelector("span");
          if (label && label.scrollWidth > label.clientWidth + 1)
            out.push(`${name} is cut short`);
        }
        if (nav.scrollWidth > nav.clientWidth + 1)
          out.push("<the bar scrolls>");
        return out;
      });
      await page.screenshot({
        path: info.outputPath(`phone-nav-${zoom * 100}.png`),
      });
      expect(problems).toEqual([]);

      // The header names the open terminal whole, however big the zoom.
      const title = page.getByRole("button", { name: /^Tabs \(/ });
      await expect(title).toContainText("desktop 1");
      const cut = await title
        .locator("span")
        .first()
        .evaluate((el) => el.scrollWidth > el.clientWidth + 1);
      expect(cut, "the open tab's name is cut short").toBe(false);

      // The header no longer carries a second, icon-only way to the sidebar.
      await expect(page.getByRole("button", { name: "Menu" })).toHaveCount(0);

      // One tap each, and the bar says where you are.
      await bar.getByRole("button", { name: "Board" }).click();
      await expect(bar.getByRole("button", { name: "Board" })).toHaveAttribute(
        "aria-current",
        "page",
      );
      await bar.getByRole("button", { name: "Graph" }).click();
      await expect(bar.getByRole("button", { name: "Graph" })).toHaveAttribute(
        "aria-current",
        "page",
      );
      await expect(
        bar.getByRole("button", { name: "Board" }),
      ).not.toHaveAttribute("aria-current", "page");
      await bar.getByRole("button", { name: "Terminals" }).click();
      await expect(
        bar.getByRole("button", { name: "Terminals" }),
      ).toHaveAttribute("aria-current", "page");
      await bar.getByRole("button", { name: "Sidebar" }).click();
      await expect(
        bar.getByRole("button", { name: "Sidebar" }),
      ).toHaveAttribute("aria-expanded", "true");
      // Terminals goes back to the terminal open before the board.
      expect(await routes(page)).toEqual([
        "open kanban",
        "open graph",
        "jump 2",
        "sidebar",
      ]);
      expect(errors).toEqual([]);
    });

    test("a second tap on Terminals lists every terminal, in words", async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      await mount(page, zoom);
      const bar = page.getByRole("navigation", { name: "Main" });
      await bar.getByRole("button", { name: "Terminals" }).click();

      const sheet = page.getByTestId("terminals-sheet");
      await expect(sheet).toBeVisible();
      await expect(
        sheet.getByRole("heading", { name: "Terminals" }),
      ).toBeVisible();
      const rows = sheet
        .getByRole("region", { name: "Open on this phone" })
        .getByRole("button");
      await expect(rows).toHaveText(["shell", "desktop 1"]);
      for (const box of await rows.evaluateAll((els) =>
        els.map((e) => e.getBoundingClientRect().height),
      )) {
        expect(box).toBeGreaterThanOrEqual(44);
      }
      // Visible is not seen: the sheet slides in, and something drawn over it
      // still counts as visible. Wait for it to settle, then ask the page
      // what a finger on each row would actually touch.
      await page.waitForFunction(() =>
        document.getAnimations().every((a) => a.playState !== "running"),
      );
      const covered = await rows.evaluateAll((els) =>
        els
          .filter((e) => {
            const r = e.getBoundingClientRect();
            const hit = document.elementFromPoint(
              r.left + r.width / 2,
              r.top + r.height / 2,
            );
            return hit === null || !e.contains(hit);
          })
          .map((e) => e.textContent),
      );
      expect(covered, "rows a tap would not reach").toEqual([]);
      // Every control in the sheet stays on the screen at every zoom.
      const offscreen = await sheet.evaluate((root) => {
        const screen = document.documentElement.clientWidth;
        return [...root.querySelectorAll("button")]
          .filter((b) => b.getBoundingClientRect().right > screen + 0.5)
          .map((b) => b.textContent);
      });
      expect(offscreen, "controls off the screen").toEqual([]);
      await page.screenshot({
        path: info.outputPath(`phone-terminals-${zoom * 100}.png`),
      });

      const scan = await new AxeBuilder({ page })
        .include('[data-testid="terminals-sheet"]')
        .withTags(WCAG_TAGS)
        .analyze();
      expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

      await rows.filter({ hasText: "shell" }).click();
      await expect(sheet).toBeHidden();
      expect(await routes(page)).toEqual(["jump 1"]);
    });
  });
}

test("the phone's chrome passes axe, and the keyboard reaches the bar in order", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await mount(page, 1);

  const scan = await new AxeBuilder({ page })
    .include('[data-testid="phone-chrome"]')
    .withTags(WCAG_TAGS)
    .withRules(["target-size"])
    .analyze();
  await info.attach(`axe-phone-nav-${info.project.name}.json`, {
    body: JSON.stringify(scan.violations, null, 2),
    contentType: "application/json",
  });
  expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

  // Focus runs top to bottom: the header, then the bar left to right. WebKit
  // skips buttons on Tab unless told otherwise, so the order is read from the
  // DOM's own sequential focus order rather than from key presses.
  const order = await page
    .getByTestId("phone-chrome")
    .evaluate((root) =>
      [
        ...root.querySelectorAll<HTMLElement>(
          "button, [href], input, [tabindex]",
        ),
      ]
        .filter((el) => el.tabIndex >= 0 && el.getClientRects().length > 0)
        .map(
          (el) => el.getAttribute("aria-label") ?? el.textContent?.trim() ?? "",
        ),
    );
  const barAt = order.indexOf("Board");
  expect(barAt).toBeGreaterThan(order.indexOf("More"));
  expect(order.slice(barAt)).toEqual([...AREAS]);

  // And a keyboard user sees where focus is.
  const board = page
    .getByRole("navigation", { name: "Main" })
    .getByRole("button", { name: "Board" });
  await board.focus();
  const ring = await board.evaluate((el) => getComputedStyle(el).boxShadow);
  expect(ring).not.toBe("none");
});

// The tab bar is phone chrome, keyed to the phone build. A desktop window as
// narrow as a phone is still the desktop app and must never grow one.
test("a phone-narrow desktop window gets no tab bar", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await page.setViewportSize(PHONE);
  await installTauriShellBridge(page, BACKEND, {});
  await page.goto("/", { waitUntil: "load" });
  await expect(page.locator("[data-room]")).toBeVisible({ timeout: 30_000 });
  await expect(page.getByTestId("phone-tab-bar")).toHaveCount(0);
  await expect(page.getByTestId("terminals-sheet")).toHaveCount(0);
});
