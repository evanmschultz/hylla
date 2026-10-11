import { copyFileSync, mkdirSync } from "node:fs";
import path from "node:path";
import {
  expect,
  type Locator,
  type Page,
  type TestInfo,
  test,
} from "@playwright/test";
import { BACKEND, SETTINGS_ROUTES, transitionsDone } from "./a11y-ipc";
import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { openPinnedBox } from "./card-box";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { installTauriShellBridge } from "./tauri-shell-bridge";
import { workWrite } from "./work-writes";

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
    // No Send: the card's "Send reply" is its one Send (DL-497).
    keys: [
      "Write",
      "Preview",
      "Bold",
      "Italic",
      "Heading",
      "List",
      "Checkbox",
      "Code",
      "Link",
      "Quote",
    ],
    open: async (page, info) => {
      const id = await longCardId(page, info);
      await page.addInitScript(fakeKeyboard);
      await page.goto("/kanban.html", { waitUntil: "load" });
      const opener = page.locator(`[data-board-card-id="${id}"]`);
      await expect(opener).toBeVisible({ timeout: 30_000 });
      await opener.click();
      await mountPhoneHandling(page);
      await addTheBar(page);
      const detail = page.getByTestId("kanban-card-detail");
      // The card opens with its box folded (DL-605 item 3): the reader opens
      // it, then taps it to type.
      await openPinnedBox(detail);
      const box = detail.getByRole("textbox", {
        name: `Your reply to: ${HEADLINE}`,
      });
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
        // A narrow phone scrolls the keys sideways under a Hide key that stays.
        await key.scrollIntoViewIfNeeded();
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

/**
 * DL-497: the card's bar writes Markdown on the selection, and its Preview is
 * what the posted card shows. The card is this case's own: one question
 * answered with the text typed here, beside one still open, so the posted
 * answer and the preview are drawn by the same page from the same words.
 */
test("card: Markdown keys act on the selection, and Preview is the posted card's own rendering", async ({
  page,
}, info) => {
  phoneAndTabletOnly(info);
  const TEXT = "**Ship** it, with `care`:\n\n- [ ] notes\n> said once";
  const key = `e2e-bar-preview-${info.project.name}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: "e2e-orchestrator",
    column: "backlog",
    title: "Bar preview",
    body: "Minted by phone-keyboard-bar.spec.ts.",
  }) as { node_id: string };
  const done = workWrite("hylla_question_ask", {
    card_id: key,
    author: "e2e-orchestrator",
    title: "Posted already?",
    body: "Answered below.",
  }) as { node_id: string };
  workWrite("hylla_question_answer", {
    question_id: done.node_id,
    author: "e2e-orchestrator",
    body: TEXT,
  });
  workWrite("hylla_question_ask", {
    card_id: key,
    author: "e2e-orchestrator",
    title: "Write it here?",
    body: "Typed into, never sent.",
  });

  await page.addInitScript(fakeKeyboard);
  await page.goto("/kanban.html", { waitUntil: "load" });
  const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  await mountPhoneHandling(page);
  await addTheBar(page);
  const detail = page.getByTestId("kanban-card-detail");
  await openPinnedBox(detail);
  const box = detail.getByRole("textbox", {
    name: "Your reply to: Write it here?",
  });
  await box.blur();
  await box.click();
  const bar = keysBar(page);
  await expect(bar).toBeVisible();
  await expect(bar.getByRole("button", { name: /send/i })).toHaveCount(0);

  // On the selection: one word made bold, nothing else touched.
  await box.fill("make this bold");
  await box.evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(5, 9));
  await bar.getByRole("button", { name: "Bold" }).click();
  await expect(box).toHaveValue("make **this** bold");
  await expect(box).toBeFocused();
  expect(
    await box.evaluate((el: HTMLTextAreaElement) => [
      el.selectionStart,
      el.selectionEnd,
    ]),
  ).toEqual([7, 11]);
  // Nothing selected: the marks go in with the caret between them.
  await box.evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(0, 0));
  await bar.getByRole("button", { name: "Code" }).scrollIntoViewIfNeeded();
  await bar.getByRole("button", { name: "Code" }).click();
  await page.keyboard.type("x");
  await expect(box).toHaveValue("`x`make **this** bold");
  await picture(page, info, "card-markdown-keys");

  // Preview of what was typed is the posted reply's own rendering.
  await box.fill(TEXT);
  await bar.getByRole("button", { name: "Preview" }).click();
  const preview = detail.getByRole("region", {
    name: "Preview of your reply",
  });
  await expect(preview).toBeVisible();
  await expect(preview).toBeFocused();
  await expect(box).toBeHidden();
  await expect(bar.getByRole("button", { name: "Preview" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  // Rendered, not the marks as typed.
  await expect(preview.getByText("Ship", { exact: true })).toBeVisible();
  await expect(preview).not.toContainText("**");
  const posted = detail.locator("[data-entry-id] [data-card-text]").first();
  // As drawn: an empty `style` attribute, which the engine leaves on a
  // checkbox once anything has touched its style, draws nothing.
  const drawn = (el: Element) => {
    const copy = el.cloneNode(true) as Element;
    for (const e of [copy, ...copy.querySelectorAll("[style]")]) {
      if (e.getAttribute("style") === "") e.removeAttribute("style");
    }
    return copy.outerHTML;
  };
  expect(await preview.locator("[data-card-text]").evaluate(drawn)).toBe(
    await posted.evaluate(drawn),
  );
  await picture(page, info, "card-preview");

  await bar.getByRole("button", { name: "Write" }).click();
  await expect(box).toBeVisible();
  await expect(box).toBeFocused();
  await expect(box).toHaveValue(TEXT);
  // Never sent: the card is this case's own and is left as it is.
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
