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
import { installTauriShellBridge } from "./tauri-shell-bridge";

/**
 * COMPOSE IS ONE TAP AWAY AND USES THE PHONE'S WRITING KEYBOARD (DL-453).
 * The phone's terminal bar carries Compose beside Keys; one tap opens the box
 * focused, with autocorrect, capitals and spell check on unless the one
 * setting turns autocorrect and capitals off.
 *
 * The bar is the app's own, mounted for a terminal with no shell behind it
 * (`mount/compose.tsx`); nothing answers in place of the desktop. So what a
 * box holds is read back from what the box SAYS: a box read as empty says
 * "Nothing to insert", a box read as holding text says the shell is not
 * running and keeps the text. Bytes reaching a live shell are proven in
 * `TerminalKeyBar.test.tsx`, and on the paired simulator.
 */

const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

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

/**
 * How tall a band a press lands on `target` in, through its centre: the hit
 * area a finger gets, which can be larger than what is drawn.
 */
async function pressReach(target: Locator): Promise<number> {
  return target.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const x = r.left + r.width / 2;
    const y = r.top + r.height / 2;
    const lands = (dy: number) => {
      const top = document.elementFromPoint(x, y + dy);
      return top !== null && (top === el || el.contains(top));
    };
    let up = 0;
    while (lands(-(up + 1))) up += 1;
    let down = 0;
    while (lands(down + 1)) down += 1;
    return up + down + 1;
  });
}

/** Whether a press at the centre of `target` lands on it. */
async function onTop(target: Locator): Promise<boolean> {
  return target.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const top = document.elementFromPoint(
      r.left + r.width / 2,
      r.top + r.height / 2,
    );
    return top !== null && (top === el || el.contains(top));
  });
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

/** The terminal's bar, mounted for a terminal with no shell. */
async function bar(
  page: Page,
  options: { autocorrect?: boolean } = {},
): Promise<Locator> {
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content: `import { mountCompose } from "/tests/e2e/mount/compose.tsx"; mountCompose(${JSON.stringify(options)});`,
  });
  const keys = page.getByRole("toolbar", { name: "Terminal keys" });
  await expect(keys).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => document.fonts.ready);
  return keys;
}

const composeBox = (page: Page) =>
  page.getByRole("textbox", { name: "Compose" });
const insert = (page: Page) =>
  page.getByRole("button", { name: "Insert", exact: true });
const send = (page: Page) =>
  page.getByRole("button", { name: "Send", exact: true });

for (const sideways of [false, true]) {
  const way = sideways ? "sideways" : "upright";
  test(`one tap on the bar opens Compose, keyboard on, ${way}`, async ({
    page,
  }, info) => {
    phoneAndTabletOnly(info);
    await turn(page, sideways);
    const keys = await bar(page);

    const compose = keys.getByRole("button", { name: "Compose" });
    await expect(compose).toBeVisible();
    // Beside Keys, at the same finger size.
    const keysBox = await keys
      .getByRole("button", { name: "Keys" })
      .boundingBox();
    const own = await compose.boundingBox();
    expect(own?.height).toBe(keysBox?.height);
    expect(own?.height ?? 0).toBeGreaterThanOrEqual(44);
    const width = page.viewportSize()?.width ?? 0;
    for (const b of await keys.getByRole("button").all()) {
      const box = await b.boundingBox();
      expect(
        (box?.x ?? -1) >= 0 && (box?.x ?? 0) + (box?.width ?? 0) <= width,
      ).toBe(true);
    }
    await picture(page, info, `compose-bar-${way}`);

    await compose.click();
    const box = composeBox(page);
    await expect(box).toBeFocused();
    await expect(compose).toHaveAttribute("aria-expanded", "true");
    // A writing app's keyboard by default (DL-453 item 4).
    await expect(box).toHaveAttribute("autocorrect", "on");
    await expect(box).toHaveAttribute("autocapitalize", "sentences");
    await expect(box).toHaveAttribute("spellcheck", "true");

    await box.pressSequentially("hello wrld");
    for (const target of [box, insert(page), send(page)]) {
      await expect(target).toBeInViewport({ ratio: 1 });
      expect(await onTop(target)).toBe(true);
    }
    await picture(page, info, `compose-open-${way}`);

    const scan = await new AxeBuilder({ page })
      .include('[role="toolbar"][aria-label="Terminal keys"]')
      .include('textarea[aria-label="Compose"]')
      .withTags(WCAG_TAGS)
      .withRules(["target-size"])
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);

    // Announced as expandable, so the same button also collapses it.
    await compose.click();
    await expect(box).toBeHidden();
    await expect(compose).toHaveAttribute("aria-expanded", "false");
  });
}

// Dictation, and a keyboard that types for the reader (Wispr Flow), fill the
// box with an input event and no key. Insert reads what the box shows: here,
// with no shell to take it, that text is kept and the box says why.
test("Insert reads text an input event brought with no key", async ({
  page,
}, info) => {
  phoneAndTabletOnly(info);
  const keys = await bar(page);
  await keys.getByRole("button", { name: "Compose" }).click();
  const box = composeBox(page);
  await expect(box).toBeFocused();

  // One task: the text lands, its input event fires, and Insert is tapped,
  // with no key event anywhere.
  const pressed = await box.evaluate((el) => {
    const seen: string[] = [];
    for (const t of ["keydown", "keypress", "keyup"]) {
      el.addEventListener(t, (e) => seen.push((e as KeyboardEvent).key));
    }
    Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      "value",
    )?.set?.call(el, "Dictated words");
    el.dispatchEvent(
      new InputEvent("input", {
        bubbles: true,
        inputType: "insertText",
        data: "Dictated words",
      }),
    );
    [...document.querySelectorAll("button")]
      .find((b) => b.textContent === "Insert")
      ?.click();
    return seen;
  });
  expect(pressed).toEqual([]);
  const note = page.getByRole("status").filter({
    hasText: "Not inserted. This terminal's shell is not running.",
  });
  await expect(note).toBeVisible();
  await expect(box).toHaveValue("Dictated words");
  await expect(box).toHaveAccessibleDescription(
    "Not inserted. This terminal's shell is not running.",
  );
  await picture(page, info, "compose-not-running");
});

// The same text with no event at all, as a keyboard can leave it.
test("Send reads text the box shows that no event reported", async ({
  page,
}, info) => {
  phoneAndTabletOnly(info);
  const keys = await bar(page);
  await keys.getByRole("button", { name: "Compose" }).click();
  const box = composeBox(page);
  await box.evaluate((el) => {
    Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      "value",
    )?.set?.call(el, "words with no event");
  });
  await send(page).click();
  await expect(
    page.getByRole("status").filter({
      hasText: "Not sent. This terminal's shell is not running.",
    }),
  ).toBeVisible();
  await expect(box).toHaveValue("words with no event");
});

for (const [button, said] of [
  ["Insert", "Nothing to insert. The box is empty."],
  ["Send", "Nothing to send. The box is empty."],
] as const) {
  test(`${button} with nothing in the box says so and keeps it open`, async ({
    page,
  }, info) => {
    phoneAndTabletOnly(info);
    const keys = await bar(page);
    await keys.getByRole("button", { name: "Compose" }).click();
    const box = composeBox(page);
    await page.getByRole("button", { name: button, exact: true }).click();
    const note = page.getByRole("status").filter({ hasText: said });
    await expect(note).toBeVisible();
    await expect(box).toBeFocused();
    await expect(box).toHaveAccessibleDescription(said);
    await picture(page, info, `compose-empty-${button.toLowerCase()}`);
    await box.fill("a");
    await expect(note).toHaveCount(0);
  });
}

test("the setting turned off makes Compose's keyboard raw", async ({
  page,
}, info) => {
  phoneAndTabletOnly(info);
  const keys = await bar(page, { autocorrect: false });
  await keys.getByRole("button", { name: "Compose" }).click();
  const box = composeBox(page);
  await expect(box).toBeFocused();
  await expect(box).toHaveAttribute("autocorrect", "off");
  await expect(box).toHaveAttribute("autocapitalize", "off");
});

test("the desktop's settings show no Compose setting", async ({
  page,
}, info) => {
  test.skip(
    !/1280x800/.test(info.project.name),
    "the desktop build is judged at the desktop size",
  );
  await installTauriShellBridge(page, BACKEND, SETTINGS_ROUTES);
  await page.goto("/settings.html?tab=general", { waitUntil: "load" });
  const blink = page.getByRole("switch", { name: "Cursor blinking" });
  await expect(blink).toBeVisible({ timeout: 30_000 });
  // The phone's larger press area is the phone's: a desktop switch keeps the
  // one it had, a mouse needing no more.
  expect(await pressReach(blink)).toBeLessThan(44);
  await expect(
    page.getByRole("switch", { name: "Autocorrect in Compose" }),
  ).toHaveCount(0);
});
