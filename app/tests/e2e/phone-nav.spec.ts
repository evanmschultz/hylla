import { writeFileSync } from "node:fs";
import type { Page, TestInfo } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import { installTauriShellBridge } from "./tauri-shell-bridge";

/**
 * THE PHONE'S WAY AROUND: the sidebar, the terminals, the graph and the board
 * are each one tap from any screen, left to right in that order, named in
 * words, finger-sized, reached in a sensible keyboard order, and clean under
 * axe — at 100%, 150% and 200%. Terminals opens the sidebar on the list of
 * terminals.
 *
 * What is new shows as a dot on its item. The full terminal list stays one
 * tap away, regardless of how many terminals hold news.
 *
 * The phone build's own page needs a paired desktop, so this mounts the same
 * drawer and the same `PhoneNav` the phone build draws (`mount/phoneNav.tsx`)
 * on a page Vite serves, and drives them in Chromium and WebKit. What the
 * phone itself shows is seen on the simulator; this is the gate that keeps it
 * true.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
/** An iPhone 17 Pro's screen, in points. */
const PHONE = { width: 402, height: 874 };
const AREAS = ["Sidebar", "Terminals", "Graph", "Board"] as const;

function oneProjectPerEngine(info: TestInfo): void {
  test.skip(
    !["desktop-1280x800", "webkit-1280x800"].includes(info.project.name),
    "each case sets its own viewport; one project per engine covers them",
  );
}

type News = { terminals: Record<number, number>; board: number };

/** The paired computer's own name, as the phone kept it from pairing. */
const COMPUTER = "Studio-Mac-mini";

async function mount(
  page: Page,
  zoom: number,
  {
    field = false,
    news = { terminals: {}, board: 0 },
    link = "live",
    computer = COMPUTER,
  }: {
    field?: boolean;
    news?: News;
    link?: "live" | "lost";
    computer?: string | null;
  } = {},
): Promise<void> {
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
    content: `import { mountPhoneNav } from "/tests/e2e/mount/phoneNav.tsx"; await mountPhoneNav(${JSON.stringify({ field, news, link, computer })});`,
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
      // Left to right as the developer set it: Sidebar at the left end, where
      // the drawer comes from, and Board at the right end.
      const byX = await bar.evaluate((nav) =>
        [...nav.querySelectorAll("button")]
          .map((b) => ({
            name: b.textContent ?? "",
            x: b.getBoundingClientRect().left,
          }))
          .sort((a, b) => a.x - b.x)
          .map((b) => b.name),
      );
      expect(byX).toEqual([...AREAS]);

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

      // No top bar (DL-556 item 1): where you are is the lit bar item, and
      // nothing at the top offers a second search, bell or menu.
      await expect(page.locator("[data-phone-header]")).toHaveCount(0);
      await expect(page.getByRole("button", { name: /^Tabs \(/ })).toHaveCount(
        0,
      );
      for (const name of ["More", "Menu", "Agent notifications"]) {
        await expect(page.getByRole("button", { name })).toHaveCount(0);
      }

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
      // Terminals opens the sidebar on the list; a pick goes there.
      await bar.getByRole("button", { name: "Terminals" }).click();
      const drawer = page.getByRole("dialog", { name: "Sidebar" });
      await expect(drawer.getByTestId("terminals-list")).toBeVisible();
      // The open drawer is modal, so the page behind it, the bar included,
      // leaves the accessibility tree until it shuts.
      const barBehind = page.getByRole("navigation", {
        name: "Main",
        includeHidden: true,
      });
      const behind = (name: string) =>
        barBehind.getByRole("button", { name, includeHidden: true });
      await expect(behind("Terminals")).toHaveAttribute(
        "aria-expanded",
        "true",
      );
      await drawer.getByRole("button", { name: /^Terminal 1/ }).click();
      await expect(drawer).toBeHidden();
      await expect(
        bar.getByRole("button", { name: "Terminals" }),
      ).toHaveAttribute("aria-current", "page");
      // Sidebar opens the same drawer on its panels, not on the list.
      await bar.getByRole("button", { name: "Sidebar" }).click();
      await expect(behind("Sidebar")).toHaveAttribute("aria-expanded", "true");
      await expect(drawer.getByText("Files panel")).toBeVisible();
      await expect(drawer.getByTestId("terminals-list")).toHaveCount(0);
      await page.screenshot({
        path: info.outputPath(`phone-sidebar-${zoom * 100}.png`),
      });
      expect(await routes(page)).toEqual([
        "open kanban",
        "open graph",
        "drawer open",
        "jump 2",
        "drawer open",
      ]);
      expect(errors).toEqual([]);
    });

    test("Terminals opens the sidebar on every terminal, in words", async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      await mount(page, zoom);
      const bar = page.getByRole("navigation", { name: "Main" });
      await bar.getByRole("button", { name: "Terminals" }).click();

      const sheet = page.getByRole("dialog", { name: "Sidebar" });
      await expect(sheet.getByTestId("terminals-list")).toBeVisible();
      await expect(
        sheet.getByRole("heading", { name: "Terminals" }),
      ).toBeVisible();
      await expect(
        sheet.getByRole("button", { name: "New terminal" }),
      ).toBeVisible();
      // ONE list: a terminal never runs on the phone, so nothing splits them
      // into the phone's and the computer's. Each row names its terminal and
      // the computer it runs on, and the one on screen says so.
      const list = sheet.getByTestId("terminals-list");
      await expect(list.getByRole("list")).toHaveCount(1);
      await expect(list).not.toContainText(/this phone/i);
      const rows = sheet.getByTestId("terminal-rows").getByRole("button");
      // The computer by the name the phone kept from pairing, as every line
      // names it (DL-685 item 4, DL-686 item 3).
      await expect(rows).toHaveText([
        /^Terminal 1on Studio-Mac-miniOn screen$/,
        /^Terminal 3on Studio-Mac-mini$/,
        /^Quiet terminalon Studio-Mac-mini$/,
      ]);
      await expect(sheet).not.toContainText(/your computer/i);
      // Each line of a row is whole on the glass, at every zoom.
      const cutLines = await rows.evaluateAll((els) =>
        els.flatMap((e) =>
          [...e.querySelectorAll("span")]
            .filter((s) => s.scrollWidth > s.clientWidth + 1)
            .map((s) => s.textContent),
        ),
      );
      expect(cutLines, "row text cut short").toEqual([]);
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
        .include('[data-testid="terminals-list"]')
        .withTags(WCAG_TAGS)
        .analyze();
      expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

      await rows.filter({ hasText: "Terminal 3" }).click();
      await expect(sheet).toBeHidden();
      expect(await routes(page)).toEqual(["drawer open", "jump 1"]);
    });

    test("+ New in the list starts a terminal", async ({ page }, info) => {
      oneProjectPerEngine(info);
      await mount(page, zoom);
      await page
        .getByRole("navigation", { name: "Main" })
        .getByRole("button", { name: "Terminals" })
        .click();
      const sheet = page.getByRole("dialog", { name: "Sidebar" });
      await sheet.getByRole("button", { name: "New terminal" }).click();
      await expect(sheet).toBeHidden();
      expect(await routes(page)).toEqual(["drawer open", "new terminal"]);
    });
  });
}

// The terminal on screen is on screen only over a live link: with the link
// lost, its row says so instead of claiming a screen it cannot reach.
test("with the link lost, the terminal on screen says Not live", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  test.setTimeout(90_000);
  const errors = collectBrowserErrors(page);
  await mount(page, 1, { link: "lost" });
  await page
    .getByRole("navigation", { name: "Main" })
    .getByRole("button", { name: "Terminals" })
    .click();
  const rows = page
    .getByRole("dialog", { name: "Sidebar" })
    .getByTestId("terminal-rows")
    .getByRole("button");
  // The name kept from pairing needs no link (DL-686 item 3).
  await expect(rows).toHaveText([
    /^Terminal 1on Studio-Mac-miniNot live$/,
    /^Terminal 3on Studio-Mac-mini$/,
    /^Quiet terminalon Studio-Mac-mini$/,
  ]);
  await expect(rows.first().getByTestId("shown-not-live")).toBeVisible();
  expect(errors).toEqual([]);
});

// A computer that never said its name, an older build or one whose command
// list leaves `desktop_name` out, is "your computer": no name is made up.
test("with no name kept and none said, each row says your computer", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  test.setTimeout(90_000);
  await mount(page, 1, { computer: null });
  await page
    .getByRole("navigation", { name: "Main" })
    .getByRole("button", { name: "Terminals" })
    .click();
  const rows = page
    .getByRole("dialog", { name: "Sidebar" })
    .getByTestId("terminal-rows")
    .getByRole("button");
  await expect(rows).toHaveText([
    /^Terminal 1on your computerOn screen$/,
    /^Terminal 3on your computer$/,
    /^Quiet terminalon your computer$/,
  ]);
  // The sheet slides in; the picture is of it at rest.
  await page.waitForFunction(() =>
    document.getAnimations().every((a) => a.playState !== "running"),
  );
  await page.screenshot({
    path: info.outputPath("phone-terminals-no-name.png"),
  });
});

// A kept name is whatever the computer once said: long hostnames with no
// space to break at, names in other scripts, and names that are only blanks.
// Each must read whole on the glass, and a blank one names nothing.
const KEPT_NAMES = [
  {
    label: "long",
    kept: "Evans-MacBook-Pro-at-the-Stockholm-office-build-farm-node-0042.local",
    shown:
      "Evans-MacBook-Pro-at-the-Stockholm-office-build-farm-node-0042.local",
  },
  {
    label: "unicode",
    kept: "Évan’s MacBook Pro 🍎 東京",
    shown: "Évan’s MacBook Pro 🍎 東京",
  },
  { label: "rtl", kept: "حاسوب إيفان", shown: "حاسوب إيفان" },
  { label: "blank", kept: "   ", shown: "your computer" },
  { label: "empty", kept: "", shown: "your computer" },
] as const;

for (const { label, kept, shown } of KEPT_NAMES) {
  for (const zoom of [1, 2]) {
    test(`a ${label} kept name reads whole in each row at ${zoom * 100}%`, async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      test.setTimeout(90_000);
      await mount(page, zoom, { computer: kept });
      await page
        .getByRole("navigation", { name: "Main" })
        .getByRole("button", { name: "Terminals" })
        .click();
      const sheet = page.getByRole("dialog", { name: "Sidebar" });
      const rows = sheet.getByTestId("terminal-rows").getByRole("button");
      await expect(rows).toHaveCount(3);
      await page.waitForFunction(() =>
        document.getAnimations().every((a) => a.playState !== "running"),
      );
      const said = await rows.evaluateAll((els) =>
        els.map(
          (e) =>
            e.querySelector(":scope > span:nth-of-type(2) > span")
              ?.textContent ?? null,
        ),
      );
      expect(said).toEqual([`on ${shown}`, `on ${shown}`, `on ${shown}`]);
      const problems = await sheet.evaluate((root) => {
        const out: string[] = [];
        const screen = document.documentElement.clientWidth;
        for (const s of root.querySelectorAll(
          '[data-testid="terminal-rows"] span',
        )) {
          const r = s.getBoundingClientRect();
          if (s.scrollWidth > s.clientWidth + 1)
            out.push(`cut: ${s.textContent}`);
          if (r.right > screen + 0.5 || r.left < -0.5)
            out.push(`off screen: ${s.textContent}`);
        }
        if (root.scrollWidth > root.clientWidth + 1)
          out.push("<the sheet scrolls sideways>");
        return out;
      });
      await page.screenshot({
        path: info.outputPath(`phone-terminals-${label}-${zoom * 100}.png`),
      });
      expect(problems).toEqual([]);
    });
  }
}

test("the phone's chrome passes axe, and the keyboard reaches the bar in order", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await mount(page, 1);

  const scan = await new AxeBuilder({ page })
    .include('[data-testid="phone-chrome"]')
    .withTags(WCAG_TAGS)
    .analyze();
  await info.attach(`axe-phone-nav-${info.project.name}.json`, {
    body: JSON.stringify(scan.violations, null, 2),
    contentType: "application/json",
  });
  expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

  // Focus runs top to bottom, the screen, then the bar left to right, and
  // the bar is last. WebKit skips buttons on Tab unless told otherwise, so
  // the order is read from the DOM's own sequential focus order rather than
  // from key presses.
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
  const barAt = order.indexOf(AREAS[0]);
  expect(barAt).toBeGreaterThanOrEqual(0);
  expect(order.slice(barAt)).toEqual([...AREAS]);

  // And a keyboard user sees where focus is.
  const board = page
    .getByRole("navigation", { name: "Main" })
    .getByRole("button", { name: "Board" });
  await board.focus();
  const ring = await board.evaluate((el) => getComputedStyle(el).boxShadow);
  expect(ring).not.toBe("none");
});

/**
 * The bar above the keyboard can stand with the keyboard down: an answer's
 * Preview holds it, as does a hardware keyboard. It is then the bottom row,
 * and the tab bar steps aside for it as it does for the keyboard, so neither
 * sits under the other. Both are the app's own (`mount/phoneNav.tsx`).
 */
test("the tab bar steps aside while the bar above the keyboard stands", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await mount(page, 1, { field: true });
  await page.setViewportSize({ width: 375, height: 667 });
  const tabs = page.getByRole("navigation", { name: "Main" });
  const keys = page.getByRole("toolbar", { name: "Keyboard keys" });
  await expect(tabs).toBeVisible();
  await expect(keys).toHaveCount(0);

  await page.getByRole("textbox", { name: "Notes" }).click();
  await expect(keys).toBeVisible();
  await expect(tabs).toBeHidden();
  // The bar is the bottom row, whole, and nothing is drawn over its keys.
  await expect(keys).toBeInViewport({ ratio: 1 });
  const hide = keys.getByRole("button", { name: "Hide keyboard" });
  const onTop = await hide.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const top = document.elementFromPoint(
      r.left + r.width / 2,
      r.top + r.height / 2,
    );
    return top !== null && el.contains(top);
  });
  expect(onTop).toBe(true);
  await page.screenshot({
    path: info.outputPath(`bar-without-keyboard-${info.project.name}.png`),
  });

  // The bar gone, the tab bar is back.
  await hide.click();
  await expect(keys).toHaveCount(0);
  await expect(tabs).toBeVisible();
});

/**
 * What is new, as a dot on its item, never a count (DL-612): on the icon's
 * corner, inside the screen, never over its word or another item, in the
 * theme's own accent at 3:1 on the bar, and said as the item's description,
 * "New updates", its name kept as it is. It goes once the reader goes there. News never filters the drawer:
 * Terminals opens the full list, including quiet terminals, on every size.
 */
for (const [label, size] of [
  ["iPhone SE", { width: 375, height: 667 }],
  ["iPhone 17 Pro Max sideways", { width: 956, height: 440 }],
  ["iPad Pro 13", { width: 1032, height: 1376 }],
] as const) {
  test(`${label}: dots sit on their icons, and news opens the full terminal drawer`, async ({
    page,
  }, info) => {
    oneProjectPerEngine(info);
    test.setTimeout(90_000);
    const errors = collectBrowserErrors(page);
    await mount(page, 1, { news: { terminals: { 1: 2, 2: 1 }, board: 3 } });
    await page.setViewportSize(size);
    const bar = page.getByRole("navigation", { name: "Main" });
    // The screen shows terminal 2, so only its news is seen; terminal 1's is new.
    // The item keeps its name; the news is its description.
    const terminals = bar.getByRole("button", {
      name: "Terminals",
      exact: true,
    });
    const board = bar.getByRole("button", { name: "Board", exact: true });
    await expect(terminals).toBeVisible();
    await expect(board).toBeVisible();
    await expect(terminals).toHaveAccessibleDescription("New updates");
    await expect(board).toHaveAccessibleDescription("New updates");
    // No number anywhere on the bar.
    await expect(bar.locator("[data-count-bubble]")).toHaveCount(0);
    expect(await bar.textContent()).not.toMatch(/\d/);

    // The dot draws the theme's dot token, at 3:1 or more on the bar.
    const drawn = await bar.evaluate((nav) => {
      const dot = nav.querySelector<HTMLElement>("[data-new-dot]");
      if (dot === null) return null;
      const probe = document.createElement("span");
      probe.style.background = "var(--new-dot)";
      document.body.append(probe);
      const token = getComputedStyle(probe).backgroundColor;
      probe.remove();
      return {
        fill: getComputedStyle(dot).backgroundColor,
        token,
        bar: getComputedStyle(nav).backgroundColor,
      };
    });
    if (drawn === null) throw new Error("no dot drawn");
    expect(drawn.fill).toBe(drawn.token);
    const lum = (css: string) => {
      const [r, g, b] = (css.match(/[\d.]+/g) ?? []).slice(0, 3).map((v) => {
        const c = Number(v) / 255;
        return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
      });
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const [hi, lo] = [lum(drawn.fill), lum(drawn.bar)].sort((a, b) => b - a);
    expect((hi + 0.05) / (lo + 0.05)).toBeGreaterThanOrEqual(3);

    // Each dot is on its own item, whole, and covers none of its words.
    const placed = await bar.evaluate((nav) => {
      const out: string[] = [];
      const screen = document.documentElement.clientWidth;
      for (const item of nav.querySelectorAll("button")) {
        const bubble = item.querySelector("[data-new-dot]");
        if (bubble === null) continue;
        const b = bubble.getBoundingClientRect();
        // The item's word: its own child that is not the icon's box.
        const word = [...item.children].find(
          (s) => !s.hasAttribute("data-bar-icon"),
        );
        const w = word?.getBoundingClientRect();
        const i = item.getBoundingClientRect();
        if (b.left < 0 || b.right > screen)
          out.push(`${item.textContent} off screen`);
        if (b.left < i.left - 0.5 || b.right > i.right + 0.5)
          out.push(`${item.textContent}'s dot leaves its item`);
        if (
          w &&
          Math.min(b.right, w.right) - Math.max(b.left, w.left) > 0.5 &&
          Math.min(b.bottom, w.bottom) - Math.max(b.top, w.top) > 0.5
        )
          out.push(`${item.textContent}'s dot covers its word`);
      }
      return out;
    });
    expect(placed).toEqual([]);
    // The items share the bar: on an iPad they spread across it.
    const widths = await bar.evaluate((nav) =>
      [...nav.querySelectorAll("button")].map(
        (b) => b.getBoundingClientRect().width,
      ),
    );
    const barWidth = (await bar.boundingBox())?.width ?? 0;
    expect(widths.reduce((a, b) => a + b, 0)).toBeGreaterThan(barWidth - 2);
    await page.screenshot({
      path: info.outputPath(`dots-${label.replaceAll(" ", "-")}.png`),
    });

    await terminals.click();
    const sheet = page.getByRole("dialog", { name: "Sidebar" });
    await expect(sheet).toBeVisible();
    await expect(
      page.getByRole("dialog", { name: "Which terminal?" }),
    ).toHaveCount(0);
    await expect(sheet.getByTestId("terminals-list")).toBeVisible();
    expect(await routes(page)).toEqual(["drawer open"]);
    // Gone there: the Terminals dot goes; the Board's stays.
    await expect(
      page.locator('[data-bar-item="terminals"] [data-new-dot]'),
    ).toHaveCount(0);
    await expect(
      page.locator('[data-bar-item="terminals"]'),
    ).not.toHaveAttribute("aria-describedby");
    await expect(
      page.locator('[data-bar-item="board"] [data-new-dot]'),
    ).toHaveCount(1);
    await expect(page.locator('[data-bar-item="board"]')).toHaveAttribute(
      "aria-describedby",
    );
    await page.waitForFunction(() =>
      document.getAnimations().every((a) => a.playState !== "running"),
    );
    await expect(sheet).toBeInViewport({ ratio: 1 });
    await expect(
      sheet.getByRole("button", { name: "New terminal" }),
    ).toBeVisible();
    const rows = sheet.getByTestId("terminal-rows").getByRole("button");
    await expect(rows).toHaveText([
      /^Terminal 1(?:, \d+ new)?on Studio-Mac-miniOn screen.*$/,
      /^Terminal 3(?:, \d+ new)?on Studio-Mac-mini.*$/,
      /^Quiet terminalon Studio-Mac-mini$/,
    ]);
    const quiet = rows.filter({ hasText: "Quiet terminal" });
    const geometry = await quiet.evaluate(async (el) => {
      const intersection = await new Promise((resolve) => {
        const observer = new IntersectionObserver(([entry]) => {
          resolve({
            ratio: entry.intersectionRatio,
            bounding: entry.boundingClientRect.toJSON(),
            intersection: entry.intersectionRect.toJSON(),
            root: entry.rootBounds?.toJSON(),
          });
          observer.disconnect();
        });
        observer.observe(el);
      });
      const ancestors = [];
      for (let p: Element | null = el; p; p = p.parentElement) {
        const css = getComputedStyle(p);
        ancestors.push({
          tag: p.tagName,
          role: p.getAttribute("role"),
          rect: p.getBoundingClientRect().toJSON(),
          client: [p.clientWidth, p.clientHeight],
          scroll: [p.scrollWidth, p.scrollHeight, p.scrollLeft, p.scrollTop],
          overflow: [css.overflowX, css.overflowY],
          transform: css.transform,
        });
      }
      return {
        intersection,
        ancestors,
        viewport: [innerWidth, innerHeight],
        dpr: devicePixelRatio,
      };
    });
    writeFileSync(
      info.outputPath("quiet-geometry.json"),
      JSON.stringify(geometry, null, 2),
    );
    await info.attach("quiet-geometry", {
      body: JSON.stringify(geometry, null, 2),
      contentType: "application/json",
    });
    await page.screenshot({ path: info.outputPath("quiet-before-ratio.png") });
    // WebKit rounds the scrollport's 279.25px box to 279px for intersection.
    await expect(quiet).toBeInViewport({ ratio: 0.99 });
    for (const box of await rows.evaluateAll((els) =>
      els.map((e) => e.getBoundingClientRect().height),
    )) {
      expect(box).toBeGreaterThanOrEqual(44);
    }
    await page.waitForFunction(() =>
      document.getAnimations().every((a) => a.playState !== "running"),
    );
    const scan = await new AxeBuilder({ page })
      .include('[role="dialog"]')
      .withTags(WCAG_TAGS)
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
    await page.screenshot({
      path: info.outputPath(
        `terminal-drawer-${label.replaceAll(" ", "-")}.png`,
      ),
    });

    // A quiet terminal is reachable even while other terminals hold news.
    await quiet.click();
    await expect(sheet).toBeHidden();
    expect(await routes(page)).toEqual(["drawer open", "jump 3"]);
    const seen = bar.getByRole("button", { name: "Terminals", exact: true });
    await expect(seen).toBeVisible();
    await seen.click();
    await expect(sheet).toBeVisible();
    await expect(rows).toHaveCount(3);
    await rows.filter({ hasText: "Terminal 1" }).click();
    await expect(sheet).toBeHidden();
    expect(await routes(page)).toEqual([
      "drawer open",
      "jump 3",
      "drawer open",
      "jump 2",
    ]);
    expect(errors).toEqual([]);
  });
}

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
  await expect(page.getByTestId("terminals-list")).toHaveCount(0);
});
