import type { Locator, Page, TestInfo } from "@playwright/test";
import { IOS_BODY_DEFAULT_PX } from "../../src/mobile/systemTextScale";
import {
  FONT_SIZE_DEFAULT,
  FONT_SIZE_MAX,
  PHONE_TEXT_SCALE,
  roleDeclarations,
  rootFontSize,
  typeScale,
} from "../../src/modules/settings/fontSettings";
import { transitionsDone } from "./a11y-ipc";
import { AxeBuilder } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { picture } from "./picture";
import { pressOn } from "./press-on";
import { expectInsideScroller, expectNoOverlap, expectSteady } from "./steady";
import { expect, test } from "./strict-page";
import { installTauriStub } from "./tauri-stub";

/**
 * THE TERMINAL'S KEYS SHEET in a real browser: it opens, a combination is
 * picked and read before it is sent, sending closes it, and the open sheet is
 * clean under axe with finger-sized targets — at 100% and 150%.
 *
 * The phone build's own page needs a paired desktop, so this mounts the same
 * sheet (`mount/terminalKeys.tsx`) on a page Vite serves and records what it
 * would write to the terminal. The button that opens it on the phone, and the
 * write itself, are held by `TerminalKeyBar.test.tsx`; how the sheet sits over
 * a live terminal is seen on the simulator.
 */

const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
/** An iPhone 17 Pro's screen, in points. */
const PHONE = { width: 402, height: 874 };

function oneProjectPerEngine(info: TestInfo): void {
  test.skip(
    !["desktop-1280x800", "webkit-1280x800"].includes(info.project.name),
    "each case sets its own viewport; one project per engine covers them",
  );
}

async function phonePage(
  page: Page,
  zoom: number,
  sideways = false,
): Promise<void> {
  const screen = sideways
    ? { width: PHONE.height, height: PHONE.width }
    : PHONE;
  // The phone lays its page out 1/zoom as wide and scales it up.
  await page.setViewportSize({
    width: Math.round(screen.width / zoom),
    height: Math.round(screen.height / zoom),
  });
  await page.goto("/kanban.html", { waitUntil: "load" });
  // What the phone writes once its webview has taken the zoom (`useZoom.ts`):
  // sizes kept at 44 pt on the glass are read from it.
  // And the screen it keeps clear of: upright, the status bar and the home
  // bar take 62 and 34 points of an iPhone 17 Pro; sideways, the notch takes
  // 62 at each side and the home bar 21. More of a zoomed page's px.
  await page.evaluate(
    ([z, turned]) => {
      const root = document.documentElement.style;
      const pt = (n: number) => `${n / (z as number)}px`;
      root.setProperty("--app-zoom", String(z));
      root.setProperty("--safe-top", pt(turned ? 0 : 62));
      root.setProperty("--safe-bottom", pt(turned ? 21 : 34));
      root.setProperty("--safe-left", pt(turned ? 62 : 0));
      root.setProperty("--safe-right", pt(turned ? 62 : 0));
    },
    [zoom, sideways] as const,
  );
}

async function mount(
  page: Page,
  zoom: number,
  sideways = false,
  mac = true,
): Promise<void> {
  await phonePage(page, zoom, sideways);
  await page.addScriptTag({
    type: "module",
    content: `import { mountTerminalKeys } from "/tests/e2e/mount/terminalKeys.tsx"; mountTerminalKeys(${mac});`,
  });
  await expect(page.getByRole("button", { name: "Keys" })).toBeVisible({
    timeout: 30_000,
  });
  await page.evaluate(() => document.fonts.ready);
}

const sent = (page: Page) => page.evaluate(() => window.__terminalKeys);

/**
 * How far a control may move and still stand still: every button sinks a
 * pixel while it is pressed (`button.tsx`), and a run caught the pressed key
 * 0.03 px into that. A key carried off by a new line moves twelve.
 */
const PRESS_PX = 1;

/** The keys a terminal is driven with: reachable without scrolling the sheet. */
const COMMON = [
  "Escape",
  "Tab",
  "Left",
  "Down",
  "Up",
  "Right",
  "Forward Delete",
  "Control C",
];
const key = (name: string) => `terminal-key-${name}`;
const GROUPS = ["Key", "Characters", "Move", "Function", "More"] as const;
const groupToggle = (title: string) => `terminal-keys-group-${title}`;

/**
 * Every key the sheet shows now: its name and mark, the keys whose mark is
 * cut by their own box, and the pairs of keys whose boxes meet.
 */
function measureKeys(sheet: Locator) {
  return sheet.evaluate((root) => {
    const keys = [
      ...root.querySelectorAll<HTMLElement>('[data-testid^="terminal-key-"]'),
    ];
    const cut = keys
      .filter(
        (k) =>
          k.scrollWidth > k.clientWidth + 1 ||
          k.scrollHeight > k.clientHeight + 1,
      )
      .map((k) => k.getAttribute("aria-label") ?? "");
    const boxes = keys.map((k) => ({
      name: k.getAttribute("aria-label") ?? "",
      r: k.getBoundingClientRect(),
    }));
    const meet: string[] = [];
    for (let i = 0; i < boxes.length; i++) {
      for (let j = i + 1; j < boxes.length; j++) {
        const a = boxes[i].r;
        const b = boxes[j].r;
        const w = Math.min(a.right, b.right) - Math.max(a.left, b.left);
        const h = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
        if (w > 0.5 && h > 0.5) meet.push(`${boxes[i].name}|${boxes[j].name}`);
      }
    }
    return {
      names: boxes.map((b) => b.name),
      cut,
      meet,
      labels: keys.map((k) => k.textContent ?? ""),
    };
  });
}

/** Opens the group `title` in the open sheet, which closes any other. */
async function showGroup(page: Page, title: string): Promise<void> {
  const toggle = page.getByTestId(groupToggle(title));
  if ((await toggle.getAttribute("aria-expanded")) !== "true") {
    await toggle.click();
  }
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
}

/** The fill a person sees, once any colour change has finished. */
async function settledFill(page: Page, testId: string): Promise<string> {
  const el = page.getByTestId(testId);
  await expect
    .poll(() =>
      el.evaluate((node) =>
        node.getAnimations().every((a) => a.playState === "finished"),
      ),
    )
    .toBe(true);
  return el.evaluate((node) => getComputedStyle(node).backgroundColor);
}

for (const zoom of [1, 1.5, 1.55]) {
  test.describe(`the terminal's keys sheet at ${zoom * 100}%`, () => {
    // WebKit alone spends most of the 30 s default mounting under a loaded
    // host; the steps themselves are short.
    test.describe.configure({ timeout: 90_000 });

    test("opens, sends Ctrl+C, closes, and passes axe while open", async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      const errors = collectBrowserErrors(page);
      await mount(page, zoom);

      await page.getByRole("button", { name: "Keys" }).click();
      const sheet = page.getByRole("dialog", { name: "Keys" });
      await expect(sheet).toBeVisible();
      // The sheet slides in; axe reads contrast off the settled paint.
      await expect
        .poll(() =>
          sheet.evaluate((el) =>
            el.getAnimations().every((a) => a.playState === "finished"),
          ),
        )
        .toBe(true);

      const scan = await new AxeBuilder({ page })
        .include("[data-terminal-keys-sheet]")
        .withTags(WCAG_TAGS)
        .analyze();
      await info.attach(`axe-terminal-keys-${info.project.name}.json`, {
        body: JSON.stringify(scan.violations, null, 2),
        contentType: "application/json",
      });
      // Hosted CI keeps no attachment, so the failure itself names each
      // element and the colours axe read: a scan inside the sheet's fade
      // flags every label at once, a real defect one element.
      expect(
        scan.violations.map((v) => `${v.id}: ${v.help}`),
        scan.violations
          .flatMap((v) =>
            v.nodes.map(
              (n) =>
                `${n.target.join(" ")}: ${n.failureSummary ?? "axe gave no summary"}`,
            ),
          )
          .join("\n"),
      ).toEqual([]);

      // A sheet that rises from the screen's edge reads as one by its rounded
      // top corners (`Sheet`); its bottom edge is the screen's, and square.
      const corners = await sheet.evaluate((el) => {
        const cs = getComputedStyle(el);
        return [
          cs.borderTopLeftRadius,
          cs.borderTopRightRadius,
          cs.borderBottomLeftRadius,
          cs.borderBottomRightRadius,
        ].map((r) => Number.parseFloat(r));
      });
      expect(corners[0], "top left radius").toBeGreaterThanOrEqual(8);
      expect(corners.slice(1)).toEqual([corners[0], 0, 0]);

      // Nothing leaves the screen: Close above and Send below stay reachable.
      const viewport = page.viewportSize();
      for (const name of ["Close", "Send"]) {
        const box = await sheet.getByRole("button", { name }).boundingBox();
        expect(box, name).not.toBeNull();
        expect(box?.y ?? -1, name).toBeGreaterThanOrEqual(0);
        expect((box?.y ?? 0) + (box?.height ?? 0), name).toBeLessThanOrEqual(
          viewport?.height ?? 0,
        );
      }

      // An iPhone 17 Pro at its largest text: every common key shows without
      // scrolling the sheet, which showed one row of them before.
      for (const name of COMMON) {
        await expectInsideScroller(page, key(name), "terminal-keys-scroller");
      }

      // A key is pressed to see what it does in the terminal, so the sheet
      // leaves half the screen under the status bar above itself; zoomed,
      // all but the rows a row of keys needs around it (`globals.css`).
      const { room, rem } = await page.evaluate(() => {
        const root = getComputedStyle(document.documentElement);
        const top = Number.parseFloat(root.getPropertyValue("--safe-top"));
        return {
          room: window.innerHeight - (Number.isNaN(top) ? 0 : top),
          rem: Number.parseFloat(root.fontSize),
        };
      });
      const tall = (await sheet.boundingBox())?.height ?? Number.NaN;
      const leaves = Math.min(room / 2, room - 22 * rem);
      expect(room - tall, "the terminal left above").toBeGreaterThanOrEqual(
        leaves - 0.5,
      );
      if (zoom === 1) expect(tall).toBeLessThanOrEqual(room / 2 + 0.5);

      // One group open at a time, and the row that opens them stands still
      // whichever is open: it sits on the Send line, not on the keys.
      const toggles = GROUPS.map(groupToggle);
      await expectSteady(
        page,
        toggles,
        async () => {
          for (const title of [
            "Characters",
            "Move",
            "Function",
            "More",
            "Key",
          ]) {
            await showGroup(page, title);
            const open = await Promise.all(
              GROUPS.map((t) =>
                page.getByTestId(groupToggle(t)).getAttribute("aria-expanded"),
              ),
            );
            expect(open.filter((o) => o === "true")).toHaveLength(1);
          }
        },
        PRESS_PX,
      );

      // The sheet is anchored at the bottom, so a line appearing in it moves
      // every key above from under the finger. Holding a modifier, picking a
      // key and being told a combination cannot be sent move none of them.
      // Keys in the first rows, which show at every zoom: a click on one a
      // scroll away scrolls the keys, which is the click and not the sheet.
      const watched = ["Control", "Command", "Escape", "Tab", "Control C"].map(
        key,
      );
      const PRESS = PRESS_PX;
      await expectSteady(
        page,
        watched,
        async () => {
          await page.getByTestId(key("Command")).click();
          await page.getByTestId(key("Tab")).click();
          await expect(sheet.getByRole("alert")).toContainText("Mac keeps");
          await sheet.getByRole("button", { name: "Clear" }).click();
          await expect(sheet.getByRole("alert")).toHaveCount(0);
        },
        PRESS,
      );

      const send = sheet.getByRole("button", { name: "Send", exact: true });
      await expect(send).toBeDisabled();
      await sheet.getByRole("button", { name: "Control", exact: true }).click();
      await showGroup(page, "Characters");
      const c = sheet.getByRole("button", { name: "C", exact: true });
      await c.click();
      await expect(sheet.getByTestId("chord-preview")).toHaveText("⌃ + C");
      // Picked, not sent: the combination is read first.
      expect(await sent(page)).toEqual([]);

      // A finger lifts; a mouse left over the key keeps it in its hover
      // colour, which is not what the phone shows. Seen as a person sees it:
      // the picked key filled like the held modifier, the others not.
      await page.mouse.move(0, 0);
      const [picked, held, other] = [
        await settledFill(page, key("C")),
        await settledFill(page, key("Control")),
        await settledFill(page, key("D")),
      ];
      expect([picked === held, picked === other]).toEqual([true, false]);

      await page.screenshot({
        path: info.outputPath(`terminal-keys-${zoom}-${info.project.name}.png`),
      });

      await send.click();
      await expect(sheet).toBeHidden();
      expect(await sent(page)).toEqual([{ kind: "bytes", data: "\u0003" }]);

      // Close leaves without sending anything more.
      await page.getByRole("button", { name: "Keys" }).click();
      await expect(sheet).toBeVisible();
      await sheet.getByRole("button", { name: "Close" }).click();
      await expect(sheet).toBeHidden();
      expect(await sent(page)).toHaveLength(1);

      expect(errors, errors.join("\n")).toHaveLength(0);
    });

    /**
     * Sideways the screen is about 400 pt tall, and a zoomed page counts that
     * in fewer px. Held to the room the upright rule leaves, the sheet showed
     * its title row and its Send row and no key at all, with nothing to
     * scroll. It keeps the height a row of keys needs, and the rest scroll.
     */
    test("sideways, the keys are on screen and the rest scroll into reach", async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      await mount(page, zoom, true);
      await page.getByRole("button", { name: "Keys" }).click();
      const sheet = page.getByRole("dialog", { name: "Keys" });
      await expect(sheet).toBeVisible();
      await expect
        .poll(() =>
          sheet.evaluate((el) =>
            el.getAnimations().every((a) => a.playState === "finished"),
          ),
        )
        .toBe(true);

      // Close and Send stay on screen, as upright.
      const viewport = page.viewportSize();
      for (const name of ["Close", "Send"]) {
        const box = await sheet.getByRole("button", { name }).boundingBox();
        expect(box?.y ?? -1, name).toBeGreaterThanOrEqual(0);
        expect((box?.y ?? 0) + (box?.height ?? 0), name).toBeLessThanOrEqual(
          viewport?.height ?? 0,
        );
      }
      // The first row of keys shows whole, with no scrolling.
      for (const name of ["Escape", "Tab", "Left", "Down", "Up", "Right"]) {
        await expectInsideScroller(page, key(name), "terminal-keys-scroller");
      }
      // Each group's last key is a scroll away at most, no further.
      const scroller = page.getByTestId("terminal-keys-scroller");
      for (const [title, last] of [
        ["Key", "Space"],
        ["Characters", "Backslash"],
        ["Move", "Insert"],
        ["Function", "F12"],
      ]) {
        await showGroup(page, title);
        await page.getByTestId(key(last)).scrollIntoViewIfNeeded();
        await expectInsideScroller(page, key(last), "terminal-keys-scroller");
      }
      await showGroup(page, "More");
      await scroller.evaluate((el) => {
        el.scrollTop = el.scrollHeight;
      });
      const redraw = await sheet
        .getByRole("button", { name: "Redraw" })
        .boundingBox();
      const frame = await scroller.boundingBox();
      expect(
        (redraw?.y ?? 0) + (redraw?.height ?? 0),
        "Redraw's bottom edge",
      ).toBeLessThanOrEqual((frame?.y ?? 0) + (frame?.height ?? 0) + 0.5);

      await page.screenshot({
        path: info.outputPath(
          `terminal-keys-sideways-${zoom}-${info.project.name}.png`,
        ),
      });
    });

    /**
     * Upright, the keys the phone lacks past the first rows (Home, End, the
     * page keys, F1 to F12) are in view at the usual size and a scroll away
     * at most on a zoomed phone, and each sends its own bytes.
     */
    test("upright, the move and function keys scroll into reach and send", async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      await mount(page, zoom);
      await page.getByRole("button", { name: "Keys" }).click();
      const sheet = page.getByRole("dialog", { name: "Keys" });
      await expect(sheet).toBeVisible();
      for (const [title, last] of [
        ["Move", "Home"],
        ["Move", "Insert"],
        ["Function", "F12"],
      ]) {
        await showGroup(page, title);
        if (zoom === 1) {
          expect((await keysOverflow(page)).hidden, title).toBeLessThanOrEqual(
            1,
          );
        } else {
          await page.getByTestId(key(last)).scrollIntoViewIfNeeded();
        }
        await expectInsideScroller(page, key(last), "terminal-keys-scroller");
      }
      await page.getByTestId(key("F12")).click();
      await showGroup(page, "Move");
      await page.getByTestId(key("Page Down")).click();
      expect(await sent(page)).toEqual([
        { kind: "bytes", data: "\x1b[24~" },
        { kind: "bytes", data: "\x1b[6~" },
      ]);
      await page.screenshot({
        path: info.outputPath(
          `terminal-keys-scrolled-${zoom}-${info.project.name}.png`,
        ),
      });
    });

    /**
     * DL-521 item 6: a key shows the mark the keyboard prints, whole, and no
     * two keys meet. Measured on every key in every group, upright and
     * sideways.
     */
    for (const sideways of [false, true]) {
      test(`${sideways ? "sideways" : "upright"}, every key's mark is whole and no two keys meet`, async ({
        page,
      }, info) => {
        oneProjectPerEngine(info);
        await mount(page, zoom, sideways);
        await page.getByRole("button", { name: "Keys" }).click();
        const sheet = page.getByRole("dialog", { name: "Keys" });
        await expect(sheet).toBeVisible();
        await expect
          .poll(() =>
            sheet.evaluate((el) =>
              el.getAnimations().every((a) => a.playState === "finished"),
            ),
          )
          .toBe(true);

        // One group shows at a time; each is measured with the modifiers.
        const views: Awaited<ReturnType<typeof measureKeys>>[] = [];
        for (const title of GROUPS) {
          await showGroup(page, title);
          views.push(await measureKeys(sheet));
        }
        const found = {
          count: new Set(views.flatMap((v) => v.names)).size,
          cut: [...new Set(views.flatMap((v) => v.cut))],
          meet: [...new Set(views.flatMap((v) => v.meet))],
          labels: views.flatMap((v) => v.labels),
        };
        // Control: the instrument read the whole sheet.
        expect(found.count).toBeGreaterThan(35);
        expect(found.cut, "keys whose mark is cut").toEqual([]);
        expect(found.meet, "keys that meet").toEqual([]);
        // Marks, not words: only the letter keys, F-keys and Ins are letters.
        expect(
          found.labels.filter(
            (l) => /[a-z]{2,}/i.test(l) && !/^(?:F\d+|Ins)$/.test(l),
          ),
        ).toEqual([]);
        await picture(
          page,
          info,
          `terminal-keys-marks-${sideways ? "sideways" : "upright"}-${zoom}`,
        );
      });
    }

    /**
     * Folded, the sheet is one line: the terminal above it is there to be
     * scrolled and read. Unfolded, the keys are back with what was held.
     */
    test("folds to one line and back, keeping what is held", async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      await mount(page, zoom);
      await page.getByRole("button", { name: "Keys" }).click();
      const sheet = page.getByRole("dialog", { name: "Keys" });
      await expect(sheet).toBeVisible();
      await sheet.getByRole("button", { name: "Control", exact: true }).click();
      const open = (await sheet.boundingBox())?.height ?? 0;

      // The sheet's top line is its fold bar (DL-564): the room between the
      // held keys and Close folds it, where a finger lands.
      const head = sheet.locator("[data-keys-head]");
      const fold = sheet.getByTestId("terminal-keys-fold");
      await expect(fold).toHaveAccessibleName("Hide keys");
      const gap = await head.evaluate((el) => {
        const keys = [
          ...el.querySelectorAll<HTMLElement>("[data-keys-hold] button"),
        ];
        const close = el.querySelector<HTMLElement>("[data-keys-close]");
        const last = keys[keys.length - 1]?.getBoundingClientRect();
        const end = close?.getBoundingClientRect();
        if (last === undefined || end === undefined) return null;
        // Past the last held key, on its line: the room before Close, or
        // the rest of the line where Close has wrapped under it.
        const x = last.right + 6;
        const y = last.top + last.height / 2;
        const top = document.elementFromPoint(x, y);
        return {
          x,
          y,
          room: (end.top > last.bottom || x < end.left - 6) && top !== null,
          on: top?.hasAttribute("data-fold-press") ?? false,
        };
      });
      expect(gap, "the held keys and Close laid out").not.toBeNull();
      expect(gap?.room, "room on the line past the held keys").toBe(true);
      expect(gap?.on, "that room is the bar's own").toBe(true);
      await page.mouse.click(gap?.x ?? 0, gap?.y ?? 0);
      await expect(fold).toHaveAccessibleName("Show keys");
      await pressOn(page, head.locator("[data-fold-arrow]"));
      await expect(fold).toHaveAccessibleName("Hide keys");
      await expect(
        sheet.getByRole("button", { name: "Control", exact: true }),
      ).toHaveAttribute("aria-pressed", "true");
      // The arrow: the bar's middle can lie on a held key, which is its own.
      await pressOn(page, head.locator("[data-fold-arrow]"));
      await expect(page.getByTestId(key("Left"))).toHaveCount(0);
      const folded = await sheet.boundingBox();
      const close = await sheet
        .getByRole("button", { name: "Close" })
        .boundingBox();
      if (folded === null || close === null) throw new Error("not laid out");
      // One line: the Close button's own height, the margins, the home bar.
      expect(folded.height, "folded height").toBeLessThan(close.height * 2.5);
      expect(folded.height).toBeLessThan(open / 3);
      await expect(sheet).toContainText("Keys");
      await expect(sheet.locator("[data-key-marks]")).toHaveText("⌃");
      const scan = await new AxeBuilder({ page })
        .include("[data-terminal-keys-sheet]")
        .withTags(WCAG_TAGS)
        .analyze();
      expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
      await picture(page, info, `terminal-keys-folded-${zoom}`);

      await sheet.getByRole("button", { name: "Show keys" }).click();
      await expect(
        sheet.getByRole("button", { name: "Control", exact: true }),
      ).toHaveAttribute("aria-pressed", "true");
      await showGroup(page, "Characters");
      await page.getByTestId(key("C")).click();
      await sheet.getByRole("button", { name: "Send", exact: true }).click();
      expect(await sent(page)).toEqual([{ kind: "bytes", data: "\u0003" }]);
    });

    /**
     * Folded, the sheet stays while the screen under it is used, so it
     * stands above the tab bar, which itself stands above the home bar
     * inside the phone's frame: every tab is there to be pressed.
     */
    test("folded, stands above the tab bar and leaves every tab uncovered", async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      await phonePage(page, zoom);
      await page.addScriptTag({
        type: "module",
        content:
          'import { mountTerminalKeysInShell } from "/tests/e2e/mount/terminalKeys.tsx"; mountTerminalKeysInShell();',
      });
      await page.getByRole("button", { name: "Keys" }).click();
      const sheet = page.getByRole("dialog", { name: "Keys" });
      await expect(sheet).toBeVisible();
      await pressOn(page, sheet.locator("[data-keys-head] [data-fold-arrow]"));
      await expect(page.getByTestId(key("Left"))).toHaveCount(0);
      await transitionsDone(page);
      const bar = page.getByTestId("phone-tab-bar");
      const s = await sheet.boundingBox();
      const b = await bar.boundingBox();
      if (s === null || b === null) throw new Error("not laid out");
      expect(
        s.y + s.height,
        "the sheet's bottom against the bar's top",
      ).toBeLessThanOrEqual(b.y + PRESS_PX);
      // Each tab answers a press where it is drawn: nothing lies over it.
      for (const tab of await bar.getByRole("button").all()) {
        const on = await tab.evaluate((el) => {
          const r = el.getBoundingClientRect();
          const top = document.elementFromPoint(
            r.left + r.width / 2,
            r.top + r.height / 2,
          );
          return top !== null && el.contains(top);
        });
        expect(on, `${await tab.textContent()} uncovered`).toBe(true);
      }
      await picture(page, info, `terminal-keys-folded-over-tabs-${zoom}`);
    });

    /**
     * The mark that says this device holds the terminal sat over the
     * terminal's top right corner, on the first line of its output. It is in
     * the strip under the terminal and covers no part of the terminal at all.
     * The strip names no terminal: the phone's status strip is gone (DL-559
     * item 2), and the terminal list names it.
     */
    test("the mark for who holds the terminal covers none of its text", async ({
      page,
    }, info) => {
      oneProjectPerEngine(info);
      await installTauriStub(page);
      await phonePage(page, zoom);
      await page.addScriptTag({
        type: "module",
        content:
          'import { mountTerminalOwner } from "/tests/e2e/mount/terminalOwner.tsx"; mountTerminalOwner();',
      });
      const mark = page.getByTestId("terminal-owner-dot");
      await expect(mark).toBeVisible({ timeout: 30_000 });
      await page.evaluate(() => document.fonts.ready);

      await expectNoOverlap(page, "terminal-owner-dot", "owner-terminal-text");
      await expectInsideScroller(page, "terminal-owner-dot", "owner-strip");
      // The word is the mark's name, read out and drawn.
      await expect(mark).toHaveText("Yours");
      await expect(page.getByTestId("owner-strip")).not.toContainText(
        "desktop 6",
      );

      await page.screenshot({
        path: info.outputPath(
          `terminal-owner-${zoom}-${info.project.name}.png`,
        ),
      });
    });
  });
}

/**
 * A loaded phone draws the sheet a frame after the press, so its enter
 * animation does not exist when the press returns. The scan still judges the
 * sheet at rest: one taken inside the fade reads every label too faint.
 */
test("a sheet that opens a frame late is scanned at rest", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await phonePage(page, 1);
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountTerminalKeys } from "/tests/e2e/mount/terminalKeys.tsx"; mountTerminalKeys(true, true);',
  });
  const keys = page.getByRole("button", { name: "Keys" });
  await expect(keys).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => document.fonts.ready);
  // The enter drawn long, as on a loaded host, so a scan that does not wait
  // for it lands inside it rather than after it.
  await page.addStyleTag({
    content:
      "[data-terminal-keys-sheet][data-state=open]{animation-duration:2s!important}",
  });
  // No pointer: a hover or press transition on the button would be waited
  // for, and give the sheet time to start its own. Control: the press
  // returned before the sheet was drawn.
  expect(
    await keys.evaluate((el) => {
      (el as HTMLElement).click();
      return document.querySelector("[data-terminal-keys-sheet]") !== null;
    }),
    "sheet drawn when the press returned",
  ).toBe(false);
  const scan = await new AxeBuilder({ page })
    .include("[data-terminal-keys-sheet]")
    .withTags(WCAG_TAGS)
    .analyze();
  expect(
    scan.violations.map((v) => `${v.id}: ${v.help}`),
    scan.violations
      .flatMap((v) =>
        v.nodes.map(
          (n) =>
            `${n.target.join(" ")}: ${n.failureSummary ?? "axe gave no summary"}`,
        ),
      )
      .join("\n"),
  ).toEqual([]);
  // Control: the scan judged the sheet, not an empty page.
  expect(scan.passes.length, "rules the sheet passed").toBeGreaterThan(0);
});

/**
 * Two upright phones at the usual text size, in points, with the status and
 * home bars they keep clear of: a 6.1-inch iPhone, and the smallest one still
 * in use (an iPhone SE), which has no home bar.
 */
const PHONE_61 = { width: 390, height: 844, top: 47, bottom: 34 };
const PHONE_SE = { width: 375, height: 667, top: 20, bottom: 0 };
/** The developer's own phone, an iPhone 17 Pro. */
const PHONE_17_PRO = { width: 402, height: 874, top: 62, bottom: 34 };

/** Each group's keys that sat past its first row, by name. */
const FAR_KEYS: Record<(typeof GROUPS)[number], string[]> = {
  Key: ["Forward Delete", "Enter", "Backspace", "Space"],
  Characters: ["K", "Backslash"],
  Move: ["Control End", "Insert"],
  Function: ["F12"],
  More: ["Redraw"],
};

/**
 * How many lines the group buttons take, by their tops, and the px their row
 * has to spare were they on one line (negative: what one line lacks).
 */
async function groupLines(
  page: Page,
): Promise<{ lines: number; spare: number }> {
  const boxes = await Promise.all(
    GROUPS.map((t) => page.getByTestId(groupToggle(t)).boundingBox()),
  );
  // Control: every group button was laid out.
  expect(boxes.every((b) => b !== null)).toBe(true);
  const row = await page.locator("[data-keys-groups]").evaluate((el) => ({
    width: el.clientWidth,
    gap: Number.parseFloat(getComputedStyle(el).columnGap) || 0,
  }));
  const used =
    boxes.reduce((sum, b) => sum + (b?.width ?? 0), 0) +
    row.gap * (boxes.length - 1);
  return {
    lines: new Set(boxes.map((b) => Math.round(b?.y ?? -1))).size,
    spare: Math.round(row.width - used),
  };
}

async function openOn(
  page: Page,
  phone: typeof PHONE_61,
  scheme: "light" | "dark",
  iosBodyPt: number = IOS_BODY_DEFAULT_PX,
): Promise<Locator> {
  await page.emulateMedia({ colorScheme: scheme });
  await page.setViewportSize({ width: phone.width, height: phone.height });
  await page.goto("/kanban.html", { waitUntil: "load" });
  return openOnLoaded(page, phone, iosBodyPt);
}

/**
 * `openOn` on the page already loaded, as it stands: the phone's frame and
 * text sizes written, the sheet mounted and opened. A reload keeps the
 * viewport and colour scheme and drops the rest, so this is what follows one.
 */
async function openOnLoaded(
  page: Page,
  phone: typeof PHONE_61,
  iosBodyPt: number = IOS_BODY_DEFAULT_PX,
): Promise<Locator> {
  await page.evaluate(
    ([top, bottom]) => {
      const root = document.documentElement.style;
      root.setProperty("--app-zoom", "1");
      root.setProperty("--safe-top", `${top}px`);
      root.setProperty("--safe-bottom", `${bottom}px`);
      root.setProperty("--safe-left", "0px");
      root.setProperty("--safe-right", "0px");
    },
    [phone.top, phone.bottom] as const,
  );
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountTerminalKeys } from "/tests/e2e/mount/terminalKeys.tsx"; mountTerminalKeys();',
  });
  await expect(page.getByRole("button", { name: "Keys" })).toBeVisible({
    timeout: 30_000,
  });
  // The phone draws text 7/6 the desktop's at the same General size, the
  // room around it unchanged (`PHONE_TEXT_SCALE`), and follows iOS Text Size
  // with both: its root size and text roles, as `useApplyFonts` writes them.
  const system = iosBodyPt / IOS_BODY_DEFAULT_PX;
  const scale = typeScale(FONT_SIZE_DEFAULT, system * PHONE_TEXT_SCALE);
  await page.evaluate(
    ([root, decls]) => {
      document.documentElement.style.fontSize = root as string;
      for (const [name, value] of decls as [string, string][]) {
        document.documentElement.style.setProperty(name, value);
      }
    },
    [
      rootFontSize({ fontSize: FONT_SIZE_DEFAULT }, system),
      roleDeclarations(scale),
    ] as const,
  );
  // Control: the phone's body size is what the page now draws with.
  expect(
    await page.evaluate(() =>
      getComputedStyle(document.documentElement)
        .getPropertyValue("--fs-body")
        .trim(),
    ),
  ).toBe(`${scale.body}px`);
  await page.evaluate(() => document.fonts.ready);
  await page.getByRole("button", { name: "Keys" }).click();
  const sheet = page.getByRole("dialog", { name: "Keys" });
  await expect(sheet).toBeVisible();
  await transitionsDone(page);
  return sheet;
}

/** A key by its name, as a screen reader names it. */
const named = (sheet: Locator, name: string) =>
  sheet.getByRole("button", { name, exact: true });

/** How far the open group's keys run past the room they are shown in. */
function keysOverflow(page: Page) {
  return page.getByTestId("terminal-keys-scroller").evaluate((el) => ({
    hidden: el.scrollHeight - el.clientHeight,
    scrollTop: el.scrollTop,
  }));
}

/** Whether `name` lies whole inside the keys' room, as it is scrolled now. */
async function wholeInRoom(sheet: Locator, name: string): Promise<boolean> {
  const room = await sheet.getByTestId("terminal-keys-scroller").boundingBox();
  const k = await named(sheet, name).boundingBox();
  if (room === null || k === null) return false;
  return (
    k.y >= room.y - 0.5 &&
    k.y + k.height <= room.y + room.height + 0.5 &&
    k.x >= room.x - 0.5 &&
    k.x + k.width <= room.x + room.width + 0.5
  );
}

/** The scroll cue at the keys' lower or upper edge, as a person would see it. */
async function cueShows(
  sheet: Locator,
  edge: "below" | "above" = "below",
): Promise<boolean> {
  // One read of the sheet: a locator on the cue itself waits for it, and the
  // cue goes as the keys reach their end.
  return sheet.evaluate((root, sel) => {
    const el = root.querySelector(sel);
    if (el === null) return false;
    const cs = getComputedStyle(el);
    const r = el.getBoundingClientRect();
    return (
      cs.visibility !== "hidden" &&
      cs.display !== "none" &&
      Number.parseFloat(cs.opacity) > 0.5 &&
      r.height >= 8
    );
  }, `[data-keys-more-${edge}]`);
}

for (const scheme of ["light", "dark"] as const) {
  test.describe(`the keys sheet on an upright phone, ${scheme}`, () => {
    test.describe.configure({ timeout: 90_000 });

    /**
     * The developer's phone showed one row of the open group: F8 to F12 and
     * most of the letters sat in a row scrolled out of sight with nothing to
     * say so, and read as keys that were missing. Close wrapped under the
     * Hold line and the group buttons onto two lines, taking that room.
     */
    for (const phone of [PHONE_61, PHONE_17_PRO]) {
      test(`on a ${phone.width} x ${phone.height} phone, every key of every group shows with no scrolling, on one Hold line and one group line`, async ({
        page,
      }, info) => {
        oneProjectPerEngine(info);
        const sheet = await openOn(page, phone, scheme);

        // Close is on the Hold line: its middle level with a held key's.
        const close = await sheet
          .getByRole("button", { name: "Close" })
          .boundingBox();
        const held = await named(sheet, "Control").boundingBox();
        if (close === null || held === null) throw new Error("not laid out");
        expect(
          Math.abs(close.y + close.height / 2 - (held.y + held.height / 2)),
          "Close's middle against Control's",
        ).toBeLessThanOrEqual(1);

        for (const title of GROUPS) {
          await showGroup(page, title);
          // The group buttons on one line, whichever is open.
          const row = await groupLines(page);
          expect(
            row.lines,
            `group buttons' lines with ${title} open (${row.spare} px spare)`,
          ).toBe(1);

          const { hidden, scrollTop } = await keysOverflow(page);
          expect(scrollTop, `${title}: scrolled`).toBe(0);
          expect(
            hidden,
            `${title}: px of keys out of sight`,
          ).toBeLessThanOrEqual(1);
          for (const name of FAR_KEYS[title]) {
            expect(
              await wholeInRoom(sheet, name),
              `${title}: ${name} in view`,
            ).toBe(true);
          }
          // Nothing to scroll, so nothing says there is.
          expect(await cueShows(sheet), `${title}: scroll cue`).toBe(false);
          await picture(
            page,
            info,
            `terminal-keys-${phone.width}-${scheme}-${title}`,
          );
        }
      });
    }

    /**
     * The smallest phone has room for fewer rows, as has a larger iOS Text
     * Size. Where a group still runs past its room, the room says so at its
     * edge, so a row out of sight never reads as keys that are not there;
     * scrolled to its end, it says so of the rows above instead.
     */
    for (const [label, phone, bodyPt] of [
      ["a 375 x 667 phone", PHONE_SE, IOS_BODY_DEFAULT_PX],
      ["a 390 x 844 phone at iOS Text Size XL", PHONE_61, 19],
      ["a 402 x 874 phone at iOS Text Size XL", PHONE_17_PRO, 19],
    ] as const) {
      test(`on ${label}, a group that runs past its room shows that it scrolls`, async ({
        page,
      }, info) => {
        oneProjectPerEngine(info);
        const sheet = await openOn(page, phone, scheme, bodyPt);
        const shot = `terminal-keys-${phone.width}-${bodyPt}pt-${scheme}`;
        const overflowed: string[] = [];
        const scroller = page.getByTestId("terminal-keys-scroller");
        for (const title of GROUPS) {
          await showGroup(page, title);
          await scroller.evaluate((el) => {
            el.scrollTop = 0;
          });
          const { hidden } = await keysOverflow(page);
          await picture(page, info, `${shot}-${title}`);
          // A group button on a second line takes a row from the keys.
          const row = await groupLines(page);
          expect(
            row.lines,
            `group buttons' lines with ${title} open (${row.spare} px spare)`,
          ).toBe(1);
          info.annotations.push({
            type: `group row px spare, ${title} open`,
            description: String(row.spare),
          });
          if (hidden <= 1) {
            expect(
              await cueShows(sheet),
              `${title}: cue with nothing hidden`,
            ).toBe(false);
            expect(await cueShows(sheet, "above"), `${title}: upper cue`).toBe(
              false,
            );
            continue;
          }
          overflowed.push(title);
          await expect
            .poll(() => cueShows(sheet), `${title}: scroll cue`)
            .toBe(true);
          expect(
            await cueShows(sheet, "above"),
            `${title}: upper cue at the top`,
          ).toBe(false);
          await scroller.evaluate((el) => {
            el.scrollTop = el.scrollHeight;
          });
          await expect
            .poll(() => cueShows(sheet), `${title}: cue at the end`)
            .toBe(false);
          // Scrolled to the end, the rows above are the ones out of sight.
          await expect
            .poll(
              () => cueShows(sheet, "above"),
              `${title}: upper cue at the end`,
            )
            .toBe(true);
          await picture(page, info, `${shot}-${title}-end`);
          for (const name of FAR_KEYS[title]) {
            // Whole: Playwright's own scroll stops at a key partly in view.
            await named(sheet, name).evaluate((el) =>
              el.scrollIntoView({ block: "nearest" }),
            );
            expect(
              await wholeInRoom(sheet, name),
              `${title}: ${name} reached`,
            ).toBe(true);
          }
        }
        info.annotations.push({
          type: `overflowed on ${label}`,
          description: overflowed.join(", ") || "none",
        });
      });
    }
  });
}

/**
 * The chords Enter and Backspace are on the sheet for, held and sent from it
 * on the developer's phone, as the Mac's own terminal sends them at a prompt:
 * Command Delete clears the line (End, then Ctrl+U), Option Delete the word
 * behind, Shift or Option Return is a new line. Control C is one tap.
 */
test("held chords with Enter, Backspace and a symbol send the Mac's bytes; Control C is one tap", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  test.setTimeout(90_000);
  const sheet = await openOn(page, PHONE_17_PRO, "light");
  const chords: [string, string, string, string][] = [
    ["Command", "Key", "Backspace", "\x1bOF\x15"],
    ["Option", "Key", "Backspace", "\x17"],
    ["Shift", "Key", "Enter", "\x1b\r"],
    ["Option", "Key", "Enter", "\x1b\r"],
    ["Option", "Characters", "Vertical Bar", "\x1b|"],
  ];
  for (const [hold, group, name] of chords) {
    if (!(await sheet.isVisible())) {
      await page.getByRole("button", { name: "Keys" }).click();
      await expect(sheet).toBeVisible();
    }
    await named(sheet, hold).click();
    await showGroup(page, group);
    await page.getByTestId(key(name)).click();
    await sheet.getByRole("button", { name: "Send", exact: true }).click();
    await expect(sheet).toBeHidden();
  }
  expect(await sent(page)).toEqual(
    chords.map(([, , , data]) => ({ kind: "bytes", data })),
  );

  await page.getByRole("button", { name: "Keys" }).click();
  await showGroup(page, "Key");
  await page.getByTestId(key("Control C")).click();
  // Sent on the tap, with nothing held, and the keys stay for the next one.
  const all = await sent(page);
  expect(all[all.length - 1]).toEqual({ kind: "bytes", data: "\x03" });
  await expect(sheet).toBeVisible();
});

/** The sheet's state as a person reads it: what is open, held and said. */
async function sheetState(page: Page, sheet: Locator) {
  const expanded: string[] = [];
  for (const title of GROUPS) {
    if (
      (await page
        .getByTestId(groupToggle(title))
        .getAttribute("aria-expanded")) === "true"
    )
      expanded.push(title);
  }
  const held: string[] = [];
  for (const mod of ["Control", "Option", "Shift", "Command"]) {
    if ((await named(sheet, mod).getAttribute("aria-pressed")) === "true")
      held.push(mod);
  }
  return {
    expanded,
    held,
    regions: await sheet
      .locator("section[aria-labelledby]")
      .evaluateAll((els) =>
        els.map(
          (el) =>
            document.getElementById(el.getAttribute("aria-labelledby") ?? "")
              ?.textContent,
        ),
      ),
    preview: await page.getByTestId("chord-preview").innerText(),
    folded: await sheet.getAttribute("data-folded"),
  };
}

/** The sheet as it first opens: the Key group, nothing held, unfolded. */
const OPENED = {
  expanded: ["Key"],
  held: [],
  regions: ["Hold", "Key"],
  preview: "Tap a key to send it.",
  folded: null,
};

/**
 * ENTROPY (DL-576): the sheet used the way a hurried thumb uses it. Groups
 * switched faster than they draw, every modifier left held while the groups
 * go by, ^C and ⌫ hammered, the phone turned with the sheet open; then the
 * page reloaded, and the sheet opens as it first did.
 */
test("survives careless use at 402 pt, and opens as new after a reload", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  const sheet = await openOn(page, PHONE_17_PRO, "light");
  expect(await sheetState(page, sheet)).toEqual(OPENED);

  // Every group's name leads with the word it shows (WCAG 2.5.3), alike.
  const names: string[] = [];
  for (const title of GROUPS) {
    const tree = await page.getByTestId(groupToggle(title)).ariaSnapshot();
    names.push(/^- button "((?:[^"\\]|\\.)*)"/.exec(tree)?.[1] ?? tree);
  }
  expect(names).toEqual([
    "Key, hide Key keys",
    "Chars, show Characters keys",
    "Move, show Move keys",
    "Fn, show Function keys",
    "More, show More keys",
  ]);

  // Group switching spam: no wait for any group to draw before the next.
  const order = [1, 3, 0, 4, 2, 2, 1, 0, 3, 4, 4, 1, 2, 0, 3, 1, 1, 4, 0, 2];
  for (const i of order) {
    await page
      .getByTestId(groupToggle(GROUPS[i]))
      .dispatchEvent("click", undefined, { timeout: 5_000 });
  }
  // A pressed twice closes; the last toggle pressed decides what is open.
  const after = await sheetState(page, sheet);
  expect(after.expanded.length).toBeLessThanOrEqual(1);
  expect(after.regions).toEqual(["Hold", ...after.expanded]);
  await showGroup(page, "Key");
  expect((await groupLines(page)).lines).toBe(1);

  // Every modifier held, and left held while every group goes by.
  for (const mod of ["Control", "Option", "Shift", "Command"]) {
    await named(sheet, mod).click();
  }
  for (const title of [...GROUPS, ...GROUPS]) {
    await page.getByTestId(groupToggle(title)).click();
  }
  await showGroup(page, "Characters");
  const held = await sheetState(page, sheet);
  expect(held.held).toEqual(["Control", "Option", "Shift", "Command"]);
  expect(held.preview).toBe("⌃ + ⌥ + ⇧ + ⌘ + … Pick a key.");
  await page.getByTestId(key("C")).click();
  // A Command chord is the Mac's own: said, never sent.
  await expect(
    sheet.getByRole("button", { name: "Send", exact: true }),
  ).toBeDisabled();
  await expect(sheet.getByRole("alert")).toHaveText(/Mac keeps/);
  await sheet.getByRole("button", { name: "Clear", exact: true }).click();
  expect((await sheetState(page, sheet)).held).toEqual([]);
  expect(await sent(page)).toEqual([]);

  // ^C and ⌫ hammered: each tap sends once, none lost, none doubled.
  await showGroup(page, "Key");
  const ctrlC = page.getByTestId(key("Control C"));
  const back = page.getByTestId(key("Backspace"));
  for (let i = 0; i < 25; i++) {
    await ctrlC.click({ delay: 0 });
    await back.click({ delay: 0 });
  }
  const hammered = await sent(page);
  expect(
    hammered.filter((s) => s.kind === "bytes" && s.data === "\x03"),
  ).toHaveLength(25);
  expect(
    hammered.filter((s) => s.kind === "bytes" && s.data === "\x7f"),
  ).toHaveLength(25);
  expect(hammered).toHaveLength(50);

  // One thumb holds ⌫ repeating while the other takes Control: from then on
  // every key is a pick, so the held ⌫ sends no more. Two fingers, so no
  // pointer leaves ⌫ as a mouse moving to Control would.
  const thumb = (id: number) => ({
    pointerType: "touch",
    pointerId: id,
    isPrimary: id === 21,
    clientX: 1,
    clientY: 1,
  });
  await back.dispatchEvent("pointerdown", thumb(21));
  const control = named(sheet, "Control");
  await control.dispatchEvent("pointerdown", thumb(22));
  await control.dispatchEvent("pointerup", thumb(22));
  await control.dispatchEvent("click");
  await expect(control).toHaveAttribute("aria-pressed", "true");
  const whenHeld = (await sent(page)).length;
  await page.waitForTimeout(1_200);
  expect((await sent(page)).length, "sent by ⌫ after Control was held").toBe(
    whenHeld,
  );
  await back.dispatchEvent("pointerup", thumb(21));
  await sheet.getByRole("button", { name: "Clear", exact: true }).click();

  // Turned sideways with the sheet open, a modifier held, then back.
  await named(sheet, "Option").click();
  await showGroup(page, "Move");
  await page.setViewportSize({
    width: PHONE_17_PRO.height,
    height: PHONE_17_PRO.width,
  });
  await transitionsDone(page);
  await expect(sheet).toBeVisible();
  await picture(page, info, "terminal-keys-entropy-sideways");
  let turned = await sheetState(page, sheet);
  expect(turned.held).toEqual(["Option"]);
  expect(turned.expanded).toEqual(["Move"]);
  await page.setViewportSize({
    width: PHONE_17_PRO.width,
    height: PHONE_17_PRO.height,
  });
  await transitionsDone(page);
  turned = await sheetState(page, sheet);
  expect(turned.held).toEqual(["Option"]);
  expect(turned.expanded).toEqual(["Move"]);
  expect((await groupLines(page)).lines).toBe(1);
  const keysNow = await measureKeys(sheet);
  expect(keysNow.cut, "keys cut after turning back").toEqual([]);
  expect(keysNow.meet, "keys meeting after turning back").toEqual([]);
  const overflow = await keysOverflow(page);
  expect(overflow.scrollTop, "scrolled after turning back").toBe(0);
  expect(overflow.hidden, "px of keys out of sight").toBeLessThanOrEqual(1);
  await picture(page, info, "terminal-keys-entropy-upright-again");

  // The fold hammered to an odd count, turned while folded, then unfolded:
  // what was held and open is as it was.
  const fold = page.getByTestId("terminal-keys-fold");
  for (let i = 0; i < 9; i++) await fold.dispatchEvent("click");
  await expect(fold).toHaveAttribute("aria-expanded", "false");
  await page.setViewportSize({
    width: PHONE_17_PRO.height,
    height: PHONE_17_PRO.width,
  });
  await page.setViewportSize({
    width: PHONE_17_PRO.width,
    height: PHONE_17_PRO.height,
  });
  await expect(sheet.locator("[data-key-marks]")).toHaveText("⌥");
  await fold.click();
  await expect(fold).toHaveAttribute("aria-expanded", "true");
  const unfolded = await sheetState(page, sheet);
  expect(unfolded.held).toEqual(["Option"]);
  expect(unfolded.expanded).toEqual(["Move"]);

  // Reloaded mid-chord, the page itself and no new navigation: the sheet
  // opens as it first did.
  const url = page.url();
  await page.evaluate(() => {
    (window as { __beforeReload?: boolean }).__beforeReload = true;
  });
  await page.reload({ waitUntil: "load" });
  // Control: the same document, reloaded, with nothing of the last one left.
  expect(page.url()).toBe(url);
  expect(
    await page.evaluate(() => ({
      kind: (
        performance.getEntriesByType("navigation")[0] as
          | PerformanceNavigationTiming
          | undefined
      )?.type,
      carried: (window as { __beforeReload?: boolean }).__beforeReload ?? false,
    })),
  ).toEqual({ kind: "reload", carried: false });
  const again = await openOnLoaded(page, PHONE_17_PRO);
  expect(await sheetState(page, again)).toEqual(OPENED);
  expect(await sent(page)).toEqual([]);
  expect(errors).toEqual([]);
});

/**
 * Found by abuse in WebKit at 402 pt: ⌫ held repeating while Escape or Close
 * put the sheet away, and deletes went on reaching the terminal through the
 * sheet's exit animation, from a key no finger could press any more. Counted
 * from the moment the close is pressed, so no send that raced it is counted.
 */
for (const how of ["Escape", "Close"] as const) {
  test(`a held ⌫ sends nothing once the sheet starts closing, by ${how}`, async ({
    page,
  }, info) => {
    oneProjectPerEngine(info);
    test.setTimeout(60_000);
    const errors = collectBrowserErrors(page);
    const sheet = await openOn(page, PHONE_17_PRO, "light");
    // The exit animation drawn long, so a repeat would have ticks to fire
    // in: the phone's own runs longer under a slowed or zoomed display.
    await page.addStyleTag({
      content:
        "[data-terminal-keys-sheet][data-state=closed]{animation-duration:1s!important}",
    });
    // The count of sends when the close is pressed, taken before any handler
    // of the page's own runs.
    await page.evaluate((closeBy) => {
      const take = () => {
        (window as { __atClose?: number }).__atClose =
          window.__terminalKeys.length;
      };
      if (closeBy === "Escape") {
        window.addEventListener(
          "keydown",
          (e) => e.key === "Escape" && take(),
          { capture: true },
        );
      } else {
        document
          .querySelector("[data-keys-close]")
          ?.addEventListener("click", take, { capture: true });
      }
    }, how);
    const thumb = (id: number) => ({
      pointerType: "touch",
      pointerId: id,
      isPrimary: id === 21,
      clientX: 1,
      clientY: 1,
    });
    const back = page.getByTestId(key("Backspace"));
    await back.dispatchEvent("pointerdown", thumb(21));
    // Precondition: it repeats.
    await expect.poll(async () => (await sent(page)).length).toBeGreaterThan(3);
    if (how === "Escape") await page.keyboard.press("Escape");
    else {
      const close = sheet.locator("[data-keys-close]");
      await close.dispatchEvent("pointerdown", thumb(22));
      await close.dispatchEvent("pointerup", thumb(22));
      await close.dispatchEvent("click");
    }
    // Precondition: the sheet is closing, drawn, with ⌫ still on it.
    await expect(
      page.locator("[data-terminal-keys-sheet][data-state=closed]"),
    ).toHaveCount(1);
    await expect(back).toBeAttached();
    await expect(sheet).toBeHidden({ timeout: 5_000 });
    await page.waitForTimeout(500);
    const atClose = await page.evaluate(
      () => (window as { __atClose?: number }).__atClose,
    );
    expect(atClose, "the close was pressed").toBeGreaterThan(3);
    expect(
      (await sent(page)).length - (atClose ?? 0),
      `sent by ⌫ after ${how}`,
    ).toBe(0);
    expect(errors).toEqual([]);
  });
}

/**
 * Found reading the code: through the exit animation only the keys were
 * guarded. A Hold key tapped then stayed held into the next open, where every
 * key was a pick; Paste and Close still took their taps. Pressed where a
 * finger lands, so what the press reaches is the browser's own hit test.
 */
test("nothing on a closing sheet takes a tap, and the next open holds no key", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  test.setTimeout(60_000);
  const errors = collectBrowserErrors(page);
  const sheet = await openOn(page, PHONE_17_PRO, "light");
  await page.addStyleTag({
    content:
      "[data-terminal-keys-sheet][data-state=closed]{animation-duration:3s!important}",
  });
  await showGroup(page, "More");
  const control = page.getByTestId(key("Control"));
  const paste = sheet.getByRole("button", { name: "Paste" });
  const close = sheet.locator("[data-keys-close]");
  const centre = async (what: Locator) => {
    const box = await what.boundingBox();
    if (box === null) throw new Error("nothing drawn to press");
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  };
  const at = {
    control: await centre(control),
    paste: await centre(paste),
    close: await centre(close),
  };
  // Every click that reaches Close, on its way down, before any handler.
  await close.evaluate((el) => {
    (window as { __closeClicks?: number }).__closeClicks = 0;
    el.addEventListener(
      "click",
      () => {
        const w = window as { __closeClicks?: number };
        w.__closeClicks = (w.__closeClicks ?? 0) + 1;
      },
      { capture: true },
    );
  });

  await page.keyboard.press("Escape");
  // Precondition: the sheet is closing, drawn, with the three still on it.
  await expect(
    page.locator("[data-terminal-keys-sheet][data-state=closed]"),
  ).toHaveCount(1);
  await expect(paste).toBeAttached();
  for (const p of [at.control, at.paste, at.close]) {
    await page.mouse.click(p.x, p.y);
  }
  expect(
    await page.evaluate(() => ({
      held: document
        .querySelector('[data-testid="terminal-key-Control"]')
        ?.getAttribute("aria-pressed"),
      actions: window.__terminalKeyActions,
      closeClicks: (window as { __closeClicks?: number }).__closeClicks,
      closing: document
        .querySelector("[data-terminal-keys-sheet]")
        ?.getAttribute("data-state"),
    })),
  ).toEqual({ held: "false", actions: [], closeClicks: 0, closing: "closed" });

  await expect(sheet).toBeHidden({ timeout: 10_000 });
  await page.getByRole("button", { name: "Keys" }).click();
  const again = page.getByRole("dialog", { name: "Keys" });
  await expect(again).toBeVisible();
  await expect(page.getByTestId(key("Control"))).toHaveAttribute(
    "aria-pressed",
    "false",
  );
  await showGroup(page, "Key");
  await page.getByTestId(key("Escape")).click();
  expect(await sent(page), "a key on the next open was a pick").toHaveLength(1);
  expect(errors).toEqual([]);
});

/** Letters and digits only, lower case: how speech matches a spoken name. */
const spoken = (text: string) =>
  text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");

/**
 * WCAG 2.5.3 Label in Name: a voice command names a button by the words it
 * shows, so every button on the sheet has a name, as the browser computes it,
 * holding its rendered text. Marks (⌃ ← ⎋) are symbols and match nothing, so
 * they pass by themselves; the words beside them ("Ctrl", "Chars", "Fn",
 * "Ins") are what this holds. On a Mac's keys and on another desktop's.
 */
for (const mac of [true, false]) {
  test(`every button's name holds the words it shows, ${mac ? "a Mac" : "another desktop"}`, async ({
    page,
  }, info) => {
    oneProjectPerEngine(info);
    test.setTimeout(90_000);
    await mount(page, 1, false, mac);
    await page.getByRole("button", { name: "Keys" }).click();
    const sheet = page.getByRole("dialog", { name: "Keys" });
    await expect(sheet).toBeVisible();
    const seen = new Set<string>();
    for (const title of GROUPS) {
      await showGroup(page, title);
      for (const button of await sheet.getByRole("button").all()) {
        const shown = await button.innerText();
        // The name as the browser's accessibility tree has it.
        const tree = await button.ariaSnapshot();
        const name = /^- button "((?:[^"\\]|\\.)*)"/.exec(tree)?.[1];
        expect(name, `no name read from ${tree}`).toBeDefined();
        expect(
          spoken(name ?? "").includes(spoken(shown)),
          `"${name}" lacks "${shown}"`,
        ).toBe(true);
        seen.add(name ?? "");
      }
    }
    // Control: the shortened words were met, so the check above saw them.
    expect([...seen]).toEqual(
      expect.arrayContaining(
        mac
          ? ["Chars, hide Characters keys", "Fn, hide Function keys", "Insert"]
          : ["Ctrl, control", "Ctrl C, control C", "Ctrl, control Home"],
      ),
    );
  });
}

/** Each element's text, and whether it is drawn in the keys' own font. */
function inKeysFont(page: Page, selector: string) {
  return page.evaluate((sel) => {
    const probe = document.createElement("span");
    probe.className = "font-keys";
    document.body.append(probe);
    const keys = getComputedStyle(probe).fontFamily;
    probe.remove();
    return [...document.querySelectorAll<HTMLElement>(sel)].map((el) => ({
      text: (el.textContent ?? "").replace(/[\s+]/g, ""),
      keysFont: getComputedStyle(el).fontFamily === keys,
    }));
  }, selector);
}

/**
 * The marks a keyboard prints (⇧ ⌦ ⌃ ⌥ ⌘ ⎋) are drawn in the font that has
 * them: on their keys and in the line that reads a held combination back (the
 * strip's Keys button while a hold is armed is `TerminalKeyBar.test.tsx`'s).
 * The interface and code fonts have none of them, and on the phone the
 * fallback drew ⇧ and ⌦ at about half a letter's height. ⇥ stayed that small
 * in every font the phone has, so it is an icon (the test after this one).
 *
 * WHAT THIS CANNOT SEE: the size a glyph is drawn at on the phone. A Mac's
 * engines fall back to fonts that draw these marks full size either way, so
 * a measure of the ink here passes with or without the fix; the phone's own
 * fallback is seen on the simulator. The keys font's first face, the system
 * font, maps all six, read from the font's own character map.
 */
test("every key mark is drawn in the keys font, wherever it shows", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  test.setTimeout(90_000);
  await mount(page, 1);
  await page.getByRole("button", { name: "Keys" }).click();
  const sheet = page.getByRole("dialog", { name: "Keys" });
  await expect(sheet).toBeVisible();
  const marks = [
    "Shift",
    "Control",
    "Option",
    "Command",
    "Escape",
    "Tab",
    "Forward Delete",
    "Shift Tab",
    "Backspace",
    "Enter",
    "Control C",
  ];
  const onKeys = await inKeysFont(
    page,
    marks.map((m) => `[data-testid="${key(m)}"]`).join(","),
  );
  // Control: the instrument read every key it was sent to. Tab's ⇥ is an
  // icon, not a character (`Tab's mark is the size…` below), so Tab's text
  // is empty and Shift Tab's is Shift's mark.
  expect(onKeys.map((k) => k.text).sort()).toEqual(
    ["⇧", "⌃", "⌥", "⌘", "⎋", "", "⌦", "⇧", "⌫", "↩︎", "⌃C"].sort(),
  );
  // And it tells the fonts apart: a letter key is in the code font.
  await showGroup(page, "Characters");
  const letter = await inKeysFont(page, `[data-testid="${key("C")}"]`);
  expect(letter).toEqual([{ text: "C", keysFont: false }]);

  // A held combination, read back under the keys.
  await page.getByTestId(key("Shift")).click();
  await page.getByTestId(key("Control")).click();
  const preview = await inKeysFont(
    page,
    '[data-testid="chord-preview"] [data-key-marks]',
  );
  expect(preview.map((p) => p.text)).toEqual(["⌃⇧"]);
  expect(
    [...onKeys, ...preview].filter((k) => !k.keysFont),
    "marks drawn in a font that lacks them",
  ).toEqual([]);
});

/**
 * The ink of each piece of each named key's mark, CSS px: a character by the
 * extent its font draws (canvas, in the key's own computed font), an icon by
 * its drawn paths.
 */
function markInk(page: Page, names: string[]) {
  return page.evaluate((testIds) => {
    const ctx = document.createElement("canvas").getContext("2d");
    if (ctx === null) throw new Error("no 2d canvas");
    return testIds.map((id) => {
      const el = document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
      if (el === null) throw new Error(`no key ${id}`);
      const cs = getComputedStyle(el);
      ctx.font = `${cs.fontStyle} ${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
      const pieces: { mark: string; w: number; h: number }[] = [];
      const walk = (node: Node) => {
        if (node instanceof SVGSVGElement) {
          const rs = [...node.querySelectorAll("path")].map((p) =>
            p.getBoundingClientRect(),
          );
          const left = Math.min(...rs.map((r) => r.left));
          const right = Math.max(...rs.map((r) => r.right));
          const top = Math.min(...rs.map((r) => r.top));
          const bottom = Math.max(...rs.map((r) => r.bottom));
          pieces.push({
            mark: `icon:${node.getAttribute("data-key-mark") ?? "?"}`,
            w: right - left,
            h: bottom - top,
          });
          return;
        }
        if (node.nodeType === Node.TEXT_NODE) {
          // Whole characters, a variation selector kept with its mark.
          for (const ch of (node.textContent ?? "").match(/.︎?/gu) ?? []) {
            if (ch.trim() === "") continue;
            const m = ctx.measureText(ch);
            pieces.push({
              mark: ch,
              w: m.actualBoundingBoxLeft + m.actualBoundingBoxRight,
              h: m.actualBoundingBoxAscent + m.actualBoundingBoxDescent,
            });
          }
          return;
        }
        for (const c of node.childNodes) walk(c);
      };
      walk(el);
      return { id, pieces };
    });
  }, names.map(key));
}

/**
 * ⇥ drew at about half a letter's height on the phone, beside a full-size ⇧
 * and arrows: no font the phone falls back to draws it larger. Tab and Shift
 * Tab show it as large as the marks around them, at the usual text size and
 * the largest.
 *
 * WHAT THIS CANNOT SEE: which font iOS itself falls back to. A Mac's engines
 * may draw ⇥ full size from a font the phone lacks, so a glyph passing here
 * is no proof for the phone; the drawn icon is the same on both.
 */
for (const largest of [false, true]) {
  test(`Tab's mark is the size of Shift's and the arrows', ${largest ? "largest" : "usual"} text`, async ({
    page,
  }, info) => {
    oneProjectPerEngine(info);
    test.setTimeout(90_000);
    await page.setViewportSize({ width: 375, height: 667 });
    await page.goto("/kanban.html", { waitUntil: "load" });
    await page.addScriptTag({
      type: "module",
      content:
        'import { mountTerminalKeys } from "/tests/e2e/mount/terminalKeys.tsx"; mountTerminalKeys();',
    });
    await expect(page.getByRole("button", { name: "Keys" })).toBeVisible({
      timeout: 30_000,
    });
    await page.evaluate(() => document.fonts.ready);
    if (largest) {
      await page.evaluate(
        (size) => {
          document.documentElement.style.fontSize = size;
        },
        rootFontSize({ fontSize: FONT_SIZE_MAX }),
      );
    }
    await page.getByRole("button", { name: "Keys" }).click();
    await expect(page.getByRole("dialog", { name: "Keys" })).toBeVisible();

    const ink = await markInk(page, [
      "Shift",
      "Right",
      "Down",
      "Tab",
      "Shift Tab",
      "Space",
    ]);
    const piece = (id: string, i: number) => {
      const p = ink.find((k) => k.id === key(id))?.pieces[i];
      if (p === undefined) throw new Error(`no piece ${i} of ${id}`);
      return p;
    };
    const shift = piece("Shift", 0);
    const right = piece("Right", 0);
    const down = piece("Down", 0);
    // Control: the instrument read real ink from each mark it compares with.
    for (const p of [shift, right, down]) {
      expect(p.w * p.h, `${p.mark} has ink`).toBeGreaterThan(20);
    }
    // ␣ too: every font draws it as a low dash, so it is drawn as ⇥ is.
    const tabs = [piece("Tab", 0), piece("Shift Tab", 1), piece("Space", 0)];
    // Shift Tab's first mark is Shift's own, drawn as Shift's key draws it.
    expect(piece("Shift Tab", 0).mark).toBe("⇧");
    const report = tabs.map((t) => ({
      mark: t.mark,
      heightOfShift: +(t.h / shift.h).toFixed(2),
      widthOfArrow: +(t.w / right.w).toFixed(2),
    }));
    info.annotations.push({
      type: "ink",
      description: JSON.stringify({ ink, report }),
    });
    for (const r of report) {
      // As tall as Shift's mark, near enough to read as one set...
      expect
        .soft(r.heightOfShift, `${r.mark} height / ⇧ height`)
        .toBeGreaterThanOrEqual(0.6);
      expect
        .soft(r.heightOfShift, `${r.mark} height / ⇧ height`)
        .toBeLessThanOrEqual(1.25);
      // ...and about as wide as an arrow.
      expect
        .soft(r.widthOfArrow, `${r.mark} width / → width`)
        .toBeGreaterThanOrEqual(0.8);
      expect
        .soft(r.widthOfArrow, `${r.mark} width / → width`)
        .toBeLessThanOrEqual(1.6);
    }
    await picture(
      page,
      info,
      `terminal-keys-tab-mark-${largest ? "largest" : "usual"}`,
    );
  });
}

/**
 * How far a line's text reaches past the line's own box, top and bottom, CSS
 * px: the box clips (`truncate`), so a reach past it is a letter cut.
 */
function textReach(line: Locator) {
  return line.evaluate((el) => {
    const box = el.getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(el);
    const text = range.getBoundingClientRect();
    return {
      said: el.textContent ?? "",
      above: Math.max(0, box.top - text.top),
      below: Math.max(0, text.bottom - box.bottom),
    };
  });
}

/**
 * The General font size moves every rem size (`globals.css`), so a line held
 * to a fixed height in px kept 14 px text's height at 24 px: the line under
 * the keys lost the bottoms of its letters on the phone.
 */
test("at the largest font size, the lines under the keys show their letters whole", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  test.setTimeout(90_000);
  await mount(page, 1);
  await page.evaluate(
    (size) => {
      document.documentElement.style.fontSize = size;
    },
    rootFontSize({ fontSize: FONT_SIZE_MAX }),
  );
  await page.getByRole("button", { name: "Keys" }).click();
  const sheet = page.getByRole("dialog", { name: "Keys" });
  await expect(sheet).toBeVisible();

  const preview = sheet.getByTestId("chord-preview");
  const lines: Awaited<ReturnType<typeof textReach>>[] = [];
  lines.push(await textReach(preview));
  await page.getByTestId(key("Command")).click();
  await showGroup(page, "Characters");
  await page.getByTestId(key("D")).click();
  await expect(sheet.getByRole("alert")).toContainText("Mac keeps");
  lines.push(await textReach(preview));
  lines.push(await textReach(sheet.getByRole("alert")));

  // Control: each reading saw text, so a zero reach is a reading, not a miss.
  expect(lines.map((l) => l.said.length > 0)).toEqual([true, true, true]);
  expect(
    lines.filter((l) => l.above > 0.5 || l.below > 0.5),
    "lines whose letters run past their box",
  ).toEqual([]);
  await picture(page, info, "terminal-keys-largest-font");
});
