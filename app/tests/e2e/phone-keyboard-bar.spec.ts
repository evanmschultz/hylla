import { copyFileSync, mkdirSync } from "node:fs";
import path from "node:path";

import AxeBuilder from "@axe-core/playwright";
import {
  expect,
  type Locator,
  type Page,
  type TestInfo,
  test,
} from "@playwright/test";

import { BACKEND, SETTINGS_ROUTES, transitionsDone } from "./a11y-ipc";
import { BACKEND_URL } from "./backend";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { installTauriShellBridge } from "./tauri-shell-bridge";

/**
 * EVERY TEXT SCREEN OF THE PHONE HAS HYLLA'S BAR ABOVE THE KEYBOARD. iOS's
 * own bar is off for the whole app, so this bar is the one way to put the
 * keyboard away: a field with focus shows it, its Hide keyboard key lets the
 * field go, and each screen adds the keys it already has an action for. The
 * terminal keeps its own keys.
 *
 * The screens are real and their data is the live devserver's: the board's
 * card from `kanban.html`, the settings from `settings.html`. The bar is the
 * app's own, added beside them (`mount/keyboardBar.tsx`) as the phone's shell
 * adds it. The keyboard is a stand-in (`fake-keyboard.ts` says what it cannot
 * show).
 *
 * NOT HERE, and why: the file editor reads its file through a desktop command
 * the devserver does not serve, and the pairing screen through the phone's
 * own native commands. Both are seen on the paired simulator.
 *
 * SEED CONTRACT — reads the long card `fixtures/e2e-seed-board.json` writes
 * for this project's size. It never sends.
 */

const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
const HEADLINE = "Which way should long board questions be shown?";

const keysBar = (page: Page) =>
  page.getByRole("toolbar", { name: "Keyboard keys" });

/**
 * A screenshot a person reads: kept with the run, and copied to the evidence
 * folder when one is declared, since a passing run's output is swept.
 */
async function picture(
  page: Page,
  info: TestInfo,
  name: string,
): Promise<void> {
  const file = info.outputPath(`${name}.png`);
  await transitionsDone(page);
  await page.screenshot({ path: file });
  const evidence = process.env.HYLLA_E2E_EVIDENCE_DIR;
  if (evidence) {
    mkdirSync(evidence, { recursive: true });
    copyFileSync(file, path.join(evidence, `${info.project.name}-${name}.png`));
  }
}

function phoneAndTabletOnly(info: TestInfo): void {
  test.skip(
    /1280x800/.test(info.project.name),
    "the phone bar is judged at the phone and tablet sizes",
  );
}

async function turn(page: Page, sideways: boolean): Promise<void> {
  const size = page.viewportSize();
  if (!size) throw new Error("no viewport");
  const [short, long] = [size.width, size.height].sort((a, b) => a - b);
  await page.setViewportSize(
    sideways ? { width: long, height: short } : { width: short, height: long },
  );
}

async function addTheBar(page: Page): Promise<void> {
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountKeyboardBar } from "/tests/e2e/mount/keyboardBar.tsx"; mountKeyboardBar();',
  });
  await expect(page.getByTestId("keyboard-bar-host")).toBeAttached();
}

/** Where the bar stands, in whole pixels. */
async function barEdges(
  page: Page,
): Promise<{ barTop: number; barBottom: number }> {
  return page.evaluate(() => {
    const strip = document.querySelector('[data-testid="keyboard-bar"]');
    return {
      barTop: Math.round(strip?.getBoundingClientRect().top ?? -1),
      barBottom: Math.round(strip?.getBoundingClientRect().bottom ?? -1),
    };
  });
}

/** Whether focus is in `field` or anything inside it. */
async function focusedIn(field: Locator): Promise<boolean> {
  return field.evaluate((el) => el.contains(document.activeElement));
}

/** The seeded long card for this project's size, by its board id. */
async function longCardId(page: Page, info: TestInfo): Promise<string> {
  const viewport = info.project.use.viewport;
  if (viewport == null) throw new Error("the project declares no viewport");
  const size = `${viewport.width}x${viewport.height}`;
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  const board = (await res.json()) as {
    free_cards: { id: string; questions: { answers: unknown[] }[] }[];
  };
  const card = board.free_cards.find(
    (c) => c.id.includes("/e2e-long-") && c.id.endsWith(`-${size}`),
  );
  if (card === undefined)
    throw new Error(
      `no long card seeded for ${size}; the devserver runs without --seed-board`,
    );
  expect(card.questions[0].answers, "the spec never answers it").toEqual([]);
  return card.id;
}

/** A phone text screen: how a person reaches its field, and its keys. */
type TextScreen = {
  name: string;
  keys: string[];
  open: (page: Page, info: TestInfo) => Promise<Locator>;
};

const SCREENS: TextScreen[] = [
  {
    name: "card",
    keys: ["Send"],
    open: async (page, info) => {
      const id = await longCardId(page, info);
      await page.addInitScript(fakeKeyboard);
      await page.goto("/kanban.html", { waitUntil: "load" });
      const opener = page.locator(`[data-board-card-id="${id}"]`);
      await expect(opener).toBeVisible({ timeout: 30_000 });
      await opener.click();
      await mountPhoneHandling(page);
      await addTheBar(page);
      const box = page
        .getByTestId("kanban-card-detail")
        .getByRole("textbox", { name: `Your answer to: ${HEADLINE}` });
      // The card opens with its box focused; the reader taps it to type.
      await box.blur();
      await expect(keysBar(page)).toHaveCount(0);
      return box;
    },
  },
  {
    name: "settings",
    keys: [],
    open: async (page) => {
      await page.addInitScript(fakeKeyboard);
      await installTauriShellBridge(page, BACKEND, SETTINGS_ROUTES);
      await page.goto("/settings.html", { waitUntil: "load" });
      await mountPhoneHandling(page);
      await page.addScriptTag({
        type: "module",
        content:
          'import { mountSettingsSheet } from "/tests/e2e/mount/settingsSheet.tsx"; mountSettingsSheet("shortcuts");',
      });
      await addTheBar(page);
      const field = page
        .getByTestId("phone-settings")
        .getByPlaceholder("Search shortcuts...");
      await expect(field).toBeVisible({ timeout: 30_000 });
      return field;
    },
  },
];

for (const screen of SCREENS) {
  for (const sideways of [false, true]) {
    const way = sideways ? "sideways" : "upright";
    test(`${screen.name}: a field with focus shows the bar, and Hide keyboard lets it go, ${way}`, async ({
      page,
    }, info) => {
      phoneAndTabletOnly(info);
      await turn(page, sideways);
      const field = await screen.open(page, info);
      await expect(keysBar(page)).toHaveCount(0);

      // A tap, as a person makes one, not a programmatic focus.
      await field.click();
      expect(await focusedIn(field)).toBe(true);
      const bar = keysBar(page);
      await expect(bar).toBeVisible();
      const names = await bar
        .getByRole("button")
        .evaluateAll((keys) =>
          keys.map((k) => k.getAttribute("aria-label") ?? k.textContent),
        );
      expect(names).toEqual([...screen.keys, "Hide keyboard"]);

      // Whole on screen, every key a finger's size, and on top.
      await expect(bar).toBeInViewport({ ratio: 1 });
      for (const key of await bar.getByRole("button").all()) {
        const box = await key.boundingBox();
        expect(box?.height ?? 0).toBeGreaterThanOrEqual(44);
        expect(box?.width ?? 0).toBeGreaterThanOrEqual(44);
        // A disabled key lets presses through to the bar, which keeps them.
        if (await key.isDisabled()) continue;
        const hit = await key.evaluate((el) => {
          const r = el.getBoundingClientRect();
          const top = document.elementFromPoint(
            r.left + r.width / 2,
            r.top + r.height / 2,
          );
          return top !== null && el.contains(top)
            ? "on top"
            : (top?.outerHTML.slice(0, 120) ?? "nothing");
        });
        expect(hit).toBe("on top");
      }
      const scan = await new AxeBuilder({ page })
        .include('[role="toolbar"][aria-label="Keyboard keys"]')
        .withTags(WCAG_TAGS)
        .withRules(["target-size"])
        .analyze();
      expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
      await picture(page, info, `${screen.name}-${way}-1-bar`);

      // With the keyboard up the bar stands on its edge.
      const size = page.viewportSize();
      if (!size) throw new Error("no viewport");
      const keyboard = Math.round(size.height * 0.4);
      await showKeyboard(page, keyboard);
      await expect
        .poll(() => barEdges(page))
        .toEqual(
          expect.objectContaining({ barBottom: size.height - keyboard }),
        );
      await picture(page, info, `${screen.name}-${way}-2-keyboard`);

      // One press puts the keyboard away: the field lets go, the bar goes,
      // and whatever panel holds the field stays open.
      await bar.getByRole("button", { name: "Hide keyboard" }).click();
      expect(await focusedIn(field)).toBe(false);
      await expect(keysBar(page)).toHaveCount(0);
      await showKeyboard(page, 0);
      await expect(field).toBeVisible();
      await picture(page, info, `${screen.name}-${way}-3-hidden`);
    });
  }
}

test("card: Send follows the answer", async ({ page }, info) => {
  phoneAndTabletOnly(info);
  const box = await SCREENS[0].open(page, info);
  await box.click();
  const send = keysBar(page).getByRole("button", { name: "Send" });
  await expect(send).toBeDisabled();
  await box.pressSequentially("Pin the box");
  await expect(send).toBeEnabled();
  await expect(send).toHaveAttribute("title", "Send your answer");
  // Never pressed: the seeded card stays unanswered for the specs after.
});

test("the terminal's Compose keeps the terminal's own keys, with no second bar", async ({
  page,
}, info) => {
  phoneAndTabletOnly(info);
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountCompose } from "/tests/e2e/mount/compose.tsx"; mountCompose();',
  });
  await addTheBar(page);
  const terminalKeys = page.getByRole("toolbar", { name: "Terminal keys" });
  await expect(terminalKeys).toBeVisible({ timeout: 30_000 });
  await terminalKeys.getByRole("button", { name: "Compose" }).click();
  await expect(page.getByRole("textbox", { name: "Compose" })).toBeFocused();
  // Long enough for a bar that was coming to have come.
  await page.waitForTimeout(300);
  await expect(keysBar(page)).toHaveCount(0);
});
