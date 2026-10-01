import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { expectInsideScroller, expectNoOverlap, expectSteady } from "./steady";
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

async function phonePage(page: Page, zoom: number): Promise<void> {
  // The phone lays its page out 1/zoom as wide and scales it up.
  await page.setViewportSize({
    width: Math.round(PHONE.width / zoom),
    height: Math.round(PHONE.height / zoom),
  });
  await page.goto("/kanban.html", { waitUntil: "load" });
  // What the phone writes once its webview has taken the zoom (`useZoom.ts`):
  // sizes kept at 44 pt on the glass are read from it.
  // And the screen it keeps clear of: the status bar and the home bar take
  // 62 and 34 points of an iPhone 17 Pro, more of a zoomed page's px.
  await page.evaluate((z) => {
    const root = document.documentElement.style;
    root.setProperty("--app-zoom", String(z));
    root.setProperty("--safe-top", `${62 / z}px`);
    root.setProperty("--safe-bottom", `${34 / z}px`);
  }, zoom);
}

async function mount(page: Page, zoom: number): Promise<void> {
  await phonePage(page, zoom);
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountTerminalKeys } from "/tests/e2e/mount/terminalKeys.tsx"; mountTerminalKeys();',
  });
  await expect(page.getByRole("button", { name: "Keys" })).toBeVisible({
    timeout: 30_000,
  });
  await page.evaluate(() => document.fonts.ready);
}

const sent = (page: Page) => page.evaluate(() => window.__terminalKeys);

/** The keys a terminal is driven with: reachable without scrolling the sheet. */
const COMMON = [
  "Escape",
  "Tab",
  "Left",
  "Down",
  "Up",
  "Right",
  "Enter",
  "Backspace",
  "Space",
  "C",
];
const key = (name: string) => `terminal-key-${name}`;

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
        .withRules(["target-size"])
        .analyze();
      await info.attach(`axe-terminal-keys-${info.project.name}.json`, {
        body: JSON.stringify(scan.violations, null, 2),
        contentType: "application/json",
      });
      expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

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

      // The sheet is anchored at the bottom, so a line appearing in it moves
      // every key above from under the finger. Holding a modifier, picking a
      // key and being told a combination cannot be sent move none of them.
      const watched = ["Control", "Command", "Escape", "C", "D"].map(key);
      // One pixel, and no more: every button sinks a pixel while it is
      // pressed (`button.tsx`), and a run caught the pressed key 0.03 px into
      // that. A key carried off by a new line moves twelve.
      const PRESS = 1;
      await expectSteady(
        page,
        watched,
        async () => {
          await page.getByTestId(key("Command")).click();
          await page.getByTestId(key("D")).click();
          await expect(sheet.getByRole("alert")).toContainText("Mac keeps");
          await sheet.getByRole("button", { name: "Clear" }).click();
          await expect(sheet.getByRole("alert")).toHaveCount(0);
        },
        PRESS,
      );

      const send = sheet.getByRole("button", { name: "Send", exact: true });
      await expect(send).toBeDisabled();
      await sheet.getByRole("button", { name: "Control" }).click();
      const c = sheet.getByRole("button", { name: "C", exact: true });
      await c.click();
      await expect(sheet.getByTestId("chord-preview")).toHaveText("Ctrl + C");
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
     * The mark that says this device holds the terminal sat over the
     * terminal's top right corner, on the first line of its output. It is in
     * the strip under the terminal, beside the terminal's name, and covers no
     * part of the terminal at all.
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
      // The word is the mark's name, read out whether or not there is room
      // to draw it beside the terminal's name.
      await expect(mark).toHaveText("Yours");
      await expect(page.getByTestId("owner-strip")).toContainText("desktop 6");

      await page.screenshot({
        path: info.outputPath(
          `terminal-owner-${zoom}-${info.project.name}.png`,
        ),
      });
    });
  });
}
