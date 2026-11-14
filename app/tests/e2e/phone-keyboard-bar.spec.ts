import { copyFileSync, mkdirSync } from "node:fs";
import path from "node:path";
import type {
  Locator,
  Page,
  Request,
  Response,
  TestInfo,
} from "@playwright/test";
import { BACKEND, SETTINGS_ROUTES, transitionsDone } from "./a11y-ipc";
import { AxeBuilder } from "./a11y-scan";
import { boardTile } from "./board-tile";
import { openPinnedBox, recipientWordsSight } from "./card-box";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { ownedLongCard } from "./owned-long-card";
import { expect, test } from "./strict-page";
import { installTauriShellBridge, KANBAN_ROUTES } from "./tauri-shell-bridge";
import { workWrite, workWrites } from "./work-writes";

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
 * Each long-question case owns its card so parallel drafts cannot collide.
 * It never sends.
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

/**
 * Catches "ResizeObserver loop completed with undelivered notifications": a
 * layout that settles a frame late and flickers between. It reaches the page
 * as a window `error` event only (`resize-loop.spec.ts`). Each is named with
 * the step it came in (`mark`) and the watchers that ran just before it,
 * where each was made and what it watched.
 */
async function catchLoops(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const w = window as unknown as { __loops: string[]; __step: string };
    w.__loops = [];
    w.__step = "opening";
    const ran: string[] = [];
    const Native = window.ResizeObserver;
    const nameOf = (el: Element) =>
      `${el.tagName.toLowerCase()}${Object.keys(
        (el as HTMLElement).dataset ?? {},
      )
        .map((k) => `[${k}]`)
        .join("")}`;
    window.ResizeObserver = class extends Native {
      constructor(cb: ResizeObserverCallback) {
        const made = (new Error().stack ?? "")
          .split("\n")
          .slice(1, 3)
          .join(" < ");
        super((entries, o) => {
          ran.push(
            `${made} :: ${entries.map((e) => `${nameOf(e.target)} ${Math.round(e.contentRect.width)}x${Math.round(e.contentRect.height)}`).join(", ")}`,
          );
          if (ran.length > 30) ran.shift();
          cb(entries, o);
        });
      }
    };
    window.addEventListener("error", (e) => {
      if (/ResizeObserver loop/.test(e.message))
        w.__loops.push(`${w.__step} ## ${ran.slice(-8).join(" || ")}`);
    });
  });
}

async function mark(page: Page, step: string): Promise<void> {
  await page.evaluate((s) => {
    (window as unknown as { __step: string }).__step = s;
  }, step);
}

async function loopsSeen(page: Page): Promise<string[]> {
  return page.evaluate(
    () => (window as unknown as { __loops: string[] }).__loops,
  );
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

/** Each typing case owns its reply target so parallel drafts cannot collide. */
async function longCard(
  page: Page,
  info: TestInfo,
  fixedCase: string,
): Promise<{ id: string; column: string }> {
  return ownedLongCard(page, info, "bar", fixedCase);
}

/** A phone text screen: how a person reaches its field, and its keys. */
type TextScreen = {
  name: string;
  keys: string[];
  open: (page: Page, info: TestInfo, fixedCase: string) => Promise<Locator>;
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
    open: async (page, info, fixedCase) => {
      const card = await longCard(page, info, fixedCase);
      await page.addInitScript(fakeKeyboard);
      await page.goto("/kanban.html", { waitUntil: "load" });
      const opener = await boardTile(page, card.id, { column: card.column });
      await expect(opener).toBeVisible();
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
      const field = await screen.open(
        page,
        info,
        sideways ? "card-sideways" : "card-upright",
      );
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
  // Keep the load barrier: a failure must name what was still in flight.
  const navigationStarted = performance.now();
  const lifecycle: { event: string; elapsedMs: number }[] = [];
  const requests = new Map<
    Request,
    {
      url: string;
      method: string;
      resourceType: string;
      elapsedMs: number;
      status?: number;
      outcome?: string;
    }
  >();
  const elapsedMs = () => Math.round(performance.now() - navigationStarted);
  const requested = (request: Request) => {
    requests.set(request, {
      url: request.url(),
      method: request.method(),
      resourceType: request.resourceType(),
      elapsedMs: elapsedMs(),
    });
  };
  const finished = (request: Request) => {
    const entry = requests.get(request);
    if (entry) entry.outcome = "finished";
  };
  const failed = (request: Request) => {
    const entry = requests.get(request);
    if (entry) entry.outcome = request.failure()?.errorText ?? "failed";
  };
  const response = (reply: Response) => {
    const entry = requests.get(reply.request());
    if (entry) entry.status = reply.status();
  };
  const domReady = () =>
    lifecycle.push({ event: "domcontentloaded", elapsedMs: elapsedMs() });
  const loaded = () =>
    lifecycle.push({ event: "load", elapsedMs: elapsedMs() });
  page.on("request", requested);
  page.on("response", response);
  page.on("requestfinished", finished);
  page.on("requestfailed", failed);
  page.on("domcontentloaded", domReady);
  page.on("load", loaded);
  try {
    await page.goto("/kanban.html", { waitUntil: "load" });
  } catch (error) {
    try {
      await info.attach("kanban-navigation-failure", {
        body: JSON.stringify(
          {
            elapsedMs: elapsedMs(),
            url: page.url(),
            lifecycle,
            requests: [...requests.values()],
          },
          null,
          2,
        ),
        contentType: "application/json",
      });
    } catch (attachmentError) {
      console.warn("Could not attach navigation diagnostics:", attachmentError);
    }
    throw error;
  } finally {
    page.off("request", requested);
    page.off("response", response);
    page.off("requestfinished", finished);
    page.off("requestfailed", failed);
    page.off("domcontentloaded", domReady);
    page.off("load", loaded);
  }
  const opener = await boardTile(page, card.node_id);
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

/** Where an element is drawn, in CSS px; null where it is not drawn. */
async function edges(
  el: Locator,
): Promise<{ top: number; bottom: number } | null> {
  if ((await el.count()) === 0) return null;
  return el.evaluate((e) => {
    if ((e as HTMLElement).offsetHeight === 0) return null;
    const r = e.getBoundingClientRect();
    return { top: r.top, bottom: r.bottom };
  });
}

/**
 * A sideways phone with the keyboard down: the card ends on the tab bar, or,
 * while the bar over the keyboard stands for the preview, on that bar. Send's
 * whole row stays above whichever bar is the bottom row, and what is written
 * shows whole under the "To" row, Write and Preview alike. The card's height
 * is the phone's: the home indicator's inset under the tab bar, and the line
 * a sent comment leaves under the title.
 */
for (const size of [
  { width: 844, height: 390 },
  // The simulator's iPhone 17 Pro, held sideways.
  { width: 874, height: 402 },
  { width: 932, height: 430 },
]) {
  test(`card, sideways ${size.width}x${size.height}, keyboard down: Send stays above the tab bar and the bar over the keyboard, Write and Preview`, async ({
    page,
  }, info) => {
    phoneAndTabletOnly(info);
    const key = `e2e-bar-sideways-${info.project.name}-${size.width}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "backlog",
      title: "Sideways send",
      body: "Minted by phone-keyboard-bar.spec.ts.",
    }) as { node_id: string };
    workWrites(
      [
        [
          "hylla_card_comment",
          { card_id: key, agent_id: "builder", body: "A comment above." },
        ],
      ],
      { cardKey: key, agentId: "builder" },
    );

    await page.setViewportSize(size);
    await page.addInitScript(fakeKeyboard);
    await catchLoops(page);
    await page.goto("/kanban.html", { waitUntil: "load" });
    const opener = await boardTile(page, card.node_id);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    await mountPhoneHandling(page);
    await page.addScriptTag({
      type: "module",
      content:
        'import { mountTabBar } from "/tests/e2e/mount/tabBar.tsx"; mountTabBar(21);',
    });
    const tabBar = page.getByTestId("phone-tab-bar");
    await expect(tabBar).toBeVisible();
    await addTheBar(page);
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox");
    const send = form.getByRole("button", { name: "Send comment" });
    // Who it goes to: the "To" row, or the label line it folds into (DL-641).
    const toRow = form
      .locator('[data-testid="composer-to"], [data-testid="composer-to-line"]')
      .filter({ visible: true })
      .first();

    // One comment sent first, as on the simulator: its saved line takes a
    // line of the card's height.
    await box.click();
    await page.keyboard.type("Sent first");
    await expect(keysBar(page)).toBeVisible();
    await transitionsDone(page);
    await picture(page, info, `sideways-${size.width}-write-typing`);
    const typingAt = {
      send: await edges(send),
      bar: await edges(page.getByTestId("keyboard-bar")),
    };
    expect(
      typingAt.send?.bottom ?? Number.POSITIVE_INFINITY,
      `Send's foot above the bar's top while typing: ${JSON.stringify(typingAt)}`,
    ).toBeLessThanOrEqual((typingAt.bar?.top ?? 0) + 0.5);
    // Sent from the box: the subject here is where things are drawn, and a
    // press on Send is `board-send-once.spec.ts`'s.
    await page.keyboard.press("Control+Enter");
    await expect(detail.getByText("Comment saved.")).toBeVisible({
      timeout: 15_000,
    });
    await expect(box).toHaveValue("");

    // Empty, the keyboard put away: laid out as it is with text in the box.
    // On the simulator the "To" row unfolded and Send went under the tab bar.
    await box.click();
    await keysBar(page).getByRole("button", { name: "Hide keyboard" }).click();
    expect(await focusedIn(box)).toBe(false);
    await expect(keysBar(page)).toHaveCount(0);
    await expect(tabBar).toBeVisible();
    await transitionsDone(page);
    await picture(page, info, `sideways-${size.width}-empty-kbdown`);
    const emptyAt = await restSight(form, tabBar, send, box, toRow);
    expect
      .soft(emptyAt.sight, `empty, keyboard down: ${JSON.stringify(emptyAt)}`)
      .toEqual({ send: "above the tab bar", box: "under who", head: "" });

    // Written, then the keyboard put away: the box lets go, and the bar
    // over the keyboard goes for the tab bar.
    await box.click();
    await page.keyboard.type("Draft **bold** text");
    await keysBar(page).getByRole("button", { name: "Hide keyboard" }).click();
    expect(await focusedIn(box)).toBe(false);
    await expect(keysBar(page)).toHaveCount(0);
    await expect(tabBar).toBeVisible();
    await transitionsDone(page);
    await picture(page, info, `sideways-${size.width}-write-kbdown`);
    const writeAt = {
      send: await edges(send),
      tabBar: await edges(tabBar),
      to: await edges(toRow),
      box: await edges(box),
    };
    expect(writeAt.send, "Send is drawn").not.toBeNull();
    expect(writeAt.tabBar, "the tab bar is drawn").not.toBeNull();
    // Soft, so the preview below is judged too where this fails.
    expect
      .soft(
        writeAt.send?.bottom ?? Number.POSITIVE_INFINITY,
        `Send's foot above the tab bar's top: ${JSON.stringify(writeAt)}`,
      )
      .toBeLessThanOrEqual((writeAt.tabBar?.top ?? 0) + 0.5);
    // The text written shows whole, under the "To" row.
    expect(writeAt.box, "the box is drawn").not.toBeNull();
    expect
      .soft(
        writeAt.box?.top ?? 0,
        `the box under the "To" row: ${JSON.stringify(writeAt)}`,
      )
      .toBeGreaterThanOrEqual((writeAt.to?.bottom ?? 0) - 0.5);
    expect
      .soft(writeAt.box?.bottom ?? Number.POSITIVE_INFINITY)
      .toBeLessThanOrEqual(writeAt.send?.top ?? 0);
    expect
      .soft(await labelLineCut(form), "the label line, whole or gone")
      .toBe("");
    // The same layout as the empty box's: whether it holds text decides
    // nothing about where who it goes to, the box and Send are drawn.
    const writtenAt = await restSight(form, tabBar, send, box, toRow);
    expect
      .soft(
        writtenAt.layout,
        `written and empty alike: ${JSON.stringify({ writtenAt, emptyAt })}`,
      )
      .toBe(emptyAt.layout);

    // Preview, the keyboard still down: the bar over the keyboard stands for
    // it, the tab bar steps aside.
    await box.click();
    await keysBar(page).getByRole("button", { name: "Preview" }).click();
    const preview = form.getByRole("region", {
      name: "Preview of your comment",
    });
    await expect(preview).toBeVisible();
    await expect(tabBar).toBeHidden();
    await transitionsDone(page);
    await picture(page, info, `sideways-${size.width}-preview-kbdown`);
    const previewAt = {
      send: await edges(send),
      bar: await edges(page.getByTestId("keyboard-bar")),
      to: await edges(toRow),
      preview: await edges(preview),
    };
    expect(previewAt.bar, "the bar over the keyboard is drawn").not.toBeNull();
    expect
      .soft(
        previewAt.send?.bottom ?? Number.POSITIVE_INFINITY,
        `Send's foot above the bar's top: ${JSON.stringify(previewAt)}`,
      )
      .toBeLessThanOrEqual((previewAt.bar?.top ?? 0) + 0.5);
    expect(previewAt.to, "who it goes to is drawn").not.toBeNull();
    expect(
      previewAt.preview?.top ?? 0,
      `the preview's top border under the "To" row: ${JSON.stringify(previewAt)}`,
    ).toBeGreaterThanOrEqual((previewAt.to?.bottom ?? 0) - 0.5);
    // Its words, switch and fold arrow were cut in half at the area's top.
    expect(await labelLineCut(form), "the label line, whole or gone").toBe("");
    expect(await loopsSeen(page), "ResizeObserver loops").toEqual([]);
  });
}

/**
 * A press outside the open list of who gets it only shuts the list: what is
 * under the press does not act, and focus goes back to the box it was opened
 * from. On the simulator the tap that shut it also folded the comments.
 */
test("card: a press outside the list of who gets it only shuts it, and the box keeps focus", async ({
  page,
}, info) => {
  phoneAndTabletOnly(info);
  const key = `e2e-bar-outside-${info.project.name}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: "e2e-orchestrator",
    column: "backlog",
    title: "Press outside the list",
    body: "Minted by phone-keyboard-bar.spec.ts.",
  }) as { node_id: string };
  workWrites(
    [
      [
        "hylla_card_comment",
        { card_id: key, agent_id: "builder", body: "A comment above." },
      ],
    ],
    { cardKey: key, agentId: "builder" },
  );
  await page.addInitScript(fakeKeyboard);
  await page.goto("/kanban.html", { waitUntil: "load" });
  const opener = await boardTile(page, card.node_id);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  await mountPhoneHandling(page);
  await addTheBar(page);
  const detail = page.getByTestId("kanban-card-detail");
  await openPinnedBox(detail);
  const form = detail.getByTestId("kanban-comment-form");
  const box = form.getByRole("textbox");
  const fold = detail.getByRole("button", { name: /^(Hide|Show) comments$/ });
  await expect(fold).toHaveAttribute("aria-expanded", "true");

  await box.click();
  await page.keyboard.type("Half written");
  const who = form
    .locator(
      '[data-testid="composer-to-line"], button[aria-label="Add recipient"]',
    )
    .filter({ visible: true })
    .first();
  await who.click();
  const menu = page.getByRole("menu");
  await expect(menu).toBeVisible();
  // At the fold's left end, clear of the list, which opens under the box.
  const at = await fold.boundingBox();
  if (at === null) throw new Error("the comments' fold is not drawn");
  await page.mouse.click(at.x + 8, at.y + at.height / 2);
  await expect(menu).toHaveCount(0);
  await transitionsDone(page);
  await picture(page, info, "outside-press");
  await expect(fold, "the press folded nothing").toHaveAttribute(
    "aria-expanded",
    "true",
  );
  await expect(box).toBeFocused();
  await expect(box).toHaveValue("Half written");
  // The next press is the page's again.
  await fold.click();
  await expect(fold).toHaveAttribute("aria-expanded", "false");
});

/** Whether the card's author row and the reply box's To chips take room. */
async function rowsShown(
  detail: Locator,
): Promise<{ madeBy: boolean; to: boolean }> {
  return detail.evaluate((card) => {
    const shown = (el: Element) =>
      el.getClientRects().length > 0 && el.getBoundingClientRect().height > 0;
    return {
      madeBy: [...card.querySelectorAll("[data-card-made-by]")].some(shown),
      to: [
        ...card.querySelectorAll(
          '[data-testid="kanban-comment-form"] [data-composer-to]',
        ),
      ].some(shown),
    };
  });
}

/**
 * What the page saw while a finger was held down outside the list: each
 * frame read with the list gone, inside the press's 1 s rest
 * (`OutsideOnlyShuts`), and every event of the press that reached what is
 * under it.
 */
type Hold = {
  start: number;
  end: number;
  frames: number;
  markLost: number;
  madeByBack: number;
  rowBack: number;
  /** The thread's height and scroll position on each frame. */
  thread: { top: number; tall: number }[];
  reached: string[];
  /** What the thread measured at the press and on each frame, for a failure. */
  seen: string[];
};

/**
 * A finger held down outside the list of who gets it, opened while writing:
 * the list shuts as the finger goes down, and focus goes back to the box only
 * as it lifts, where iOS lets focus raise the keyboard. Until the lift the
 * list's button keeps its mark (`data-list-active`), so the author's row and
 * the To chips stay away and the thread is already where it rests once
 * focus is back: the close is one step, not two. Playwright's
 * `touchscreen.tap` lifts at once, so the held touch is Chromium's CDP.
 */
test.describe("with a finger held down outside the list of who gets it", () => {
  test.use({ hasTouch: true });

  test("card: a finger held outside the list shuts it, the rows stay away and the thread rests where the lift leaves it, then the box has focus", async ({
    page,
  }, info) => {
    phoneAndTabletOnly(info);
    test.skip(
      info.project.name.startsWith("webkit-"),
      "a held touch is made with Chromium's CDP; WebKit's driver has none",
    );
    const key = `e2e-bar-held-${info.project.name}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "backlog",
      title: "Hold outside the list",
      body: "Minted by phone-keyboard-bar.spec.ts.",
    }) as { node_id: string };
    // Enough thread to scroll above the box, so a row that came back above
    // would move what is read.
    workWrites(
      Array.from(
        { length: 8 },
        (_, n) =>
          [
            "hylla_card_comment",
            {
              card_id: key,
              agent_id: "builder",
              body: `Comment ${n + 1}, long enough to wrap on a phone, so the thread above the box scrolls.`,
            },
          ] as const,
      ),
      { cardKey: key, agentId: "builder" },
    );
    await page.addInitScript(fakeKeyboard);
    await page.goto("/kanban.html", { waitUntil: "load" });
    const opener = await boardTile(page, card.node_id);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    await mountPhoneHandling(page);
    await addTheBar(page);
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox");
    const thread = detail.getByTestId("kanban-card-body");
    const fold = detail.getByRole("button", { name: /^(Hide|Show) comments$/ });
    await expect(fold).toHaveAttribute("aria-expanded", "true");
    await expect(
      detail.locator("[data-card-made-by]"),
      "the card says who made it",
    ).toHaveCount(1);
    await expect(
      form.locator("[data-composer-to]").first(),
      "the box has its row of To chips",
    ).toBeAttached();

    await box.click();
    await page.keyboard.type("Half written");
    // A short phone's keyboard: the card above it is under 24rem tall, where
    // writing gives the author's row to the thread (`phoneInputs.css`).
    const tall = page.viewportSize()?.height ?? 0;
    await showKeyboard(page, tall - 360);
    await expect(box).toBeFocused();
    const who = form.locator(
      '[data-composer-to-summary] [data-testid="composer-to-line"]',
    );
    await expect(who, "who it goes to, on the box's label line").toBeVisible();
    await thread.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await who.click();
    const menu = page.getByRole("menu");
    await expect(menu).toBeVisible();
    await transitionsDone(page);
    await expect(who, "the open list's button is marked").toHaveAttribute(
      "data-list-active",
      "",
    );
    await expect
      .poll(() => rowsShown(detail), {
        message:
          "with the list open, the author's row and the To chips are away",
      })
      .toEqual({ madeBy: false, to: false });

    // A spot clear of the list and its button: the thread's own edge, or
    // the card's bar where the list covers the thread. Then the page records
    // each frame of the hold, and any event of the press that reaches it.
    const at = await detail.evaluate((card) => {
      const form = card.querySelector('[data-testid="kanban-comment-form"]');
      const thread = card.querySelector<HTMLElement>(
        '[data-testid="kanban-card-body"]',
      );
      if (form === null || thread === null) return null;
      const bottom = window.visualViewport?.height ?? window.innerHeight;
      const clear = (x: number, y: number, place: Element): boolean => {
        const hit = document.elementFromPoint(x, y);
        return (
          hit !== null &&
          place.contains(hit) &&
          hit.closest('[role="menu"], [aria-haspopup="menu"]') === null
        );
      };
      let place: Element | null = null;
      let x = 0;
      let y = 0;
      for (const candidate of [
        thread,
        card.querySelector('[data-testid="kanban-card-bar"]'),
      ]) {
        if (candidate === null) continue;
        const r = candidate.getBoundingClientRect();
        for (
          let down = Math.max(r.top, 0) + 4;
          down < Math.min(r.bottom, bottom) - 4;
          down += 8
        ) {
          if (clear(r.left + 8, down, candidate)) {
            place = candidate;
            x = r.left + 8;
            y = down;
            break;
          }
        }
        if (place !== null) break;
      }
      if (place === null) return null;
      const hold: Hold = {
        start: -1,
        end: -1,
        frames: 0,
        markLost: 0,
        madeByBack: 0,
        rowBack: 0,
        thread: [],
        reached: [],
        seen: [],
      };
      const measure = (when: string) =>
        hold.seen.push(
          `${when}: top ${thread.scrollTop} of ${thread.scrollHeight}, tall ${thread.clientHeight}, card ${card.clientHeight}, form ${form.clientHeight}, writing ${form.hasAttribute("data-composer-writing")}, line ${form.hasAttribute("data-composer-line")}, keyboard ${document.documentElement.getAttribute("data-keyboard")}, focus ${document.activeElement?.tagName}`,
        );
      (window as unknown as { __hold: Hold }).__hold = hold;
      (window as unknown as { __holdThread: HTMLElement }).__holdThread =
        thread;
      for (const kind of [
        "pointerdown",
        "pointerup",
        "mousedown",
        "mouseup",
        "touchend",
        "click",
      ])
        place.addEventListener(kind, () => hold.reached.push(kind));
      const shown = (el: Element) =>
        el.getClientRects().length > 0 && el.getBoundingClientRect().height > 0;
      const frame = () => {
        if (hold.end >= 0) return;
        const rest = performance.now() - hold.start < 1000;
        if (document.querySelector('[role="menu"]') === null && rest) {
          hold.frames += 1;
          const button = form.querySelector(
            '[data-composer-to-summary] [data-testid="composer-to-line"]',
          );
          if (button?.hasAttribute("data-list-active") !== true)
            hold.markLost += 1;
          if ([...card.querySelectorAll("[data-card-made-by]")].some(shown))
            hold.madeByBack += 1;
          if ([...form.querySelectorAll("[data-composer-to]")].some(shown))
            hold.rowBack += 1;
          hold.thread.push({
            top: thread.scrollTop,
            tall: thread.clientHeight,
          });
          measure(`frame ${hold.frames}`);
        }
        requestAnimationFrame(frame);
      };
      // Heard on the window, ahead of the list's own listeners on the
      // document: the start comes before the press's rest begins, and the
      // end before the lift gives focus back.
      window.addEventListener(
        "pointerdown",
        () => {
          hold.start = performance.now();
          measure("press");
          requestAnimationFrame(frame);
        },
        { capture: true, once: true },
      );
      const lifted = () => {
        if (hold.end < 0) hold.end = performance.now();
      };
      window.addEventListener("pointerup", lifted, { capture: true });
      window.addEventListener("touchend", lifted, { capture: true });
      return { x, y };
    });
    expect(at, "a spot clear of the list to put the finger on").not.toBeNull();
    if (at === null) return;

    const cdp = await page.context().newCDPSession(page);
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchStart",
      touchPoints: [{ x: at.x, y: at.y }],
    });
    // Held until six frames are read with the list gone, inside the rest.
    await page.evaluate(
      () =>
        new Promise<void>((done) => {
          const hold = (window as unknown as { __hold: Hold }).__hold;
          const check = () => {
            if (hold.frames >= 6 || performance.now() - hold.start > 900)
              done();
            else requestAnimationFrame(check);
          };
          check();
        }),
    );
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchEnd",
      touchPoints: [],
    });

    const readHold = () =>
      page.evaluate(() => (window as unknown as { __hold: Hold }).__hold);
    const held = await readHold();
    expect(held.end, "the page heard the finger lift").toBeGreaterThan(
      held.start,
    );
    expect(
      held.end - held.start,
      "the finger lifted inside the press's 1 s rest, where its lift gives focus back",
    ).toBeLessThan(1000);
    expect(
      held.frames,
      "frames read with the finger down and the list shut",
    ).toBeGreaterThanOrEqual(6);
    expect(
      held.markLost,
      "frames where the shut list's button lost its mark, the finger still down",
    ).toBe(0);
    expect(
      held.madeByBack,
      "frames where the card's 'Made by' row came back, the finger still down",
    ).toBe(0);
    expect(
      held.rowBack,
      "frames where the box's To chips came back, the finger still down",
    ).toBe(0);

    await expect(box, "the lift gave focus back to the box").toBeFocused();
    // The close is one step: with the finger down the thread is already
    // where it rests once focus is back, so the lift moves nothing again.
    const rest = await page.evaluate(() => {
      const thread = (window as unknown as { __holdThread: HTMLElement })
        .__holdThread;
      return { top: thread.scrollTop, tall: thread.clientHeight };
    });
    expect(
      held.thread.filter(
        (f) =>
          Math.abs(f.top - rest.top) > 1 || Math.abs(f.tall - rest.tall) > 1,
      ).length,
      `frames, the finger still down, where the thread was not yet where it rests after the lift (top ${rest.top}, tall ${rest.tall})\n${held.seen.join("\n")}`,
    ).toBe(0);
    await expect(
      who,
      "with focus back, the button's mark is gone",
    ).not.toHaveAttribute("data-list-active");
    await expect
      .poll(() => rowsShown(detail), {
        message:
          "focus in the box keeps the author's row and the To chips away",
      })
      .toEqual({ madeBy: false, to: false });
    await expect(box).toHaveValue("Half written");
    await picture(page, info, "outside-hold");
    // Read again: the press's click, had it come, comes after the lift.
    expect(
      (await readHold()).reached,
      "the press reached nothing under it",
    ).toEqual([]);
    await expect(fold, "the press folded nothing").toHaveAttribute(
      "aria-expanded",
      "true",
    );
  });
});

/**
 * Sideways, the keyboard down: every recipient is drawn whole, the label
 * stays visible, and the separate delivery line reads as one sentence.
 */
test("card, sideways 874x402, keyboard down: the folded To and the delivery line read whole", async ({
  page,
}, info) => {
  phoneAndTabletOnly(info);
  const key = `e2e-bar-names-${info.project.name}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: "e2e-orchestrator",
    column: "backlog",
    title: "Two names",
    body: "Minted by phone-keyboard-bar.spec.ts.",
  }) as { node_id: string };
  workWrites(
    [
      [
        "hylla_card_comment",
        { card_id: key, agent_id: "builder", body: "A comment above." },
      ],
    ],
    { cardKey: key, agentId: "builder" },
  );
  await page.setViewportSize({ width: 874, height: 402 });
  await page.addInitScript(fakeKeyboard);
  await catchLoops(page);
  await page.goto("/kanban.html", { waitUntil: "load" });
  const opener = await boardTile(page, card.node_id);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  await mountPhoneHandling(page);
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountTabBar } from "/tests/e2e/mount/tabBar.tsx"; mountTabBar(21);',
  });
  await addTheBar(page);
  const detail = page.getByTestId("kanban-card-detail");
  await openPinnedBox(detail);
  const form = detail.getByTestId("kanban-comment-form");
  const box = form.getByRole("textbox");
  const line = form.getByTestId("composer-to-line");

  // One sent first, as on the simulator: its saved line takes a line of the
  // card's height, and the "To" row folds into the label line.
  await mark(page, "first send");
  await box.click();
  await page.keyboard.type("Sent first");
  await page.keyboard.press("Control+Enter");
  await expect(detail.getByText("Comment saved.")).toBeVisible({
    timeout: 15_000,
  });
  await expect(box).toHaveValue("");

  // Builder first, then every default recipient, all drawn by name.
  await mark(page, "typing");
  await box.click();
  await page.keyboard.type("To both");
  await mark(page, "keyboard put away");
  await keysBar(page).getByRole("button", { name: "Hide keyboard" }).click();
  await expect(line).toBeVisible();
  await transitionsDone(page);
  await mark(page, "picking");
  await line.click();
  const menu = page.getByRole("menu");
  const tick = (name: string) =>
    menu.getByRole("menuitemcheckbox", { name, exact: true });
  const first = JSON.parse(
    (await line.getAttribute("data-recipients")) ?? "[]",
  ) as string[];
  for (const name of first) await tick(name).click();
  await tick("builder").click();
  for (const name of first) await tick(name).click();
  await mark(page, "list shut");
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await box.blur();
  const names = ["builder", ...first];
  const expectedWords = `To ${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
  await expect(line.locator("[data-composer-to-words]")).toHaveText(
    expectedWords,
  );
  await transitionsDone(page);
  await picture(page, info, "names-folded-to");
  await mark(page, "sending");
  const sight = await recipientWordsSight(line);
  expect(sight, JSON.stringify(sight)).toMatchObject({
    text: expectedWords,
    whole: true,
    ellipsis: false,
  });
  // The label stays on the line beside who it goes to (DL-641), drawn, not
  // only read out.
  const label = await form
    .locator("[data-composer-head] label")
    .evaluate((l) => ({
      text: l.textContent,
      width: l.getBoundingClientRect().width,
      clipped:
        getComputedStyle(l).clipPath !== "none" ||
        getComputedStyle(l).clip !== "auto",
    }));
  expect.soft(label, JSON.stringify(label)).toMatchObject({
    text: "Comment",
    clipped: false,
  });
  expect.soft(label.width, JSON.stringify(label)).toBeGreaterThan(40);

  await box.click();
  await page.keyboard.press("Control+Enter");
  await expect(detail.getByText("Comment saved.")).toBeVisible({
    timeout: 15_000,
  });
  const delivery = detail
    .locator("[data-entry-id]")
    .filter({ hasText: "To both" })
    .locator("[data-delivery-state]");
  await expect(delivery).toHaveText(
    `Not delivered to builder and ${first.length} more`,
    { timeout: 30_000 },
  );
  await delivery.scrollIntoViewIfNeeded();
  await transitionsDone(page);
  await picture(page, info, "names-delivery-line");
  const shape = await delivery.evaluate((li) => {
    const lineHeight = Number.parseFloat(getComputedStyle(li).lineHeight);
    const words: { top: number; left: number }[] = [];
    const walk = document.createTreeWalker(li, NodeFilter.SHOW_TEXT);
    for (let n = walk.nextNode(); n !== null; n = walk.nextNode()) {
      if (n.textContent?.trim() === "") continue;
      const range = document.createRange();
      range.selectNodeContents(n);
      for (const r of range.getClientRects())
        if (r.width > 0) words.push({ top: r.top, left: r.left });
    }
    words.sort((a, b) => a.top - b.top);
    const lefts: number[] = [];
    let lineTop = Number.NEGATIVE_INFINITY;
    for (const w of words) {
      if (w.top - lineTop > lineHeight / 2) {
        lineTop = w.top;
        lefts.push(Math.round(w.left));
      } else
        lefts[lefts.length - 1] = Math.min(
          lefts[lefts.length - 1],
          Math.round(w.left),
        );
    }
    // The whole sentence's width on one line, and the room the line has.
    const probe = document.createElement("span");
    probe.textContent = li.textContent ?? "";
    probe.style.font = getComputedStyle(li).font;
    probe.style.position = "absolute";
    probe.style.whiteSpace = "pre";
    document.body.append(probe);
    const whole = probe.getBoundingClientRect().width;
    probe.remove();
    const words0 = li.lastElementChild?.getBoundingClientRect();
    return {
      lefts,
      whole,
      room: words0 === undefined ? 0 : words0.width,
    };
  });
  // Where the whole sentence fits its room, it is one line; where it runs on,
  // each line starts at the same left.
  if (shape.whole <= shape.room - 1)
    expect(shape.lefts.length, JSON.stringify(shape)).toBe(1);
  expect(new Set(shape.lefts).size, JSON.stringify(shape)).toBe(1);
  // Nothing settled a frame late on the way.
  expect(await loopsSeen(page), "ResizeObserver loops, by step").toEqual([]);
});

/**
 * A pinned box at rest, the keyboard down: whether Send's row is above the
 * tab bar, the box under who it goes to and the label line whole, and how the
 * "To" row is laid out (`layout`: on its own row, or folded into the line).
 */
async function restSight(
  form: Locator,
  tabBar: Locator,
  send: Locator,
  box: Locator,
  to: Locator,
): Promise<{
  sight: { send: string; box: string; head: string };
  layout: string;
  shown: Record<string, unknown>;
}> {
  const sendRow = form.locator("[data-composer-send-row]");
  const at = {
    sendRow: await edges(sendRow),
    send: await edges(send),
    tabBar: await edges(tabBar),
    to: await edges(to),
    box: await edges(box),
  };
  const foot = Math.max(at.sendRow?.bottom ?? 0, at.send?.bottom ?? 0);
  const layout = await form.evaluate((f) =>
    f.hasAttribute("data-composer-line")
      ? "folded into the label line"
      : f.querySelector<HTMLElement>("[data-composer-to]")?.offsetHeight
        ? "its own row"
        : "not drawn",
  );
  return {
    sight: {
      send:
        at.send === null
          ? "not drawn"
          : foot <= (at.tabBar?.top ?? 0) + 0.5
            ? "above the tab bar"
            : `under the tab bar by ${Math.round(foot - (at.tabBar?.top ?? 0))}`,
      box:
        at.box === null
          ? "not drawn"
          : at.box.top >= (at.to?.bottom ?? 0) - 0.5
            ? "under who"
            : "over who",
      head: await labelLineCut(form),
    },
    layout,
    shown: at,
  };
}

/**
 * "" where the pinned box's label line is wholly in sight inside the card's
 * pinned area, or wholly out of it; else where it is cut.
 */
async function labelLineCut(form: Locator): Promise<string> {
  return form.evaluate((f) => {
    const head = f.querySelector<HTMLElement>("[data-composer-head]");
    const dock = f.closest<HTMLElement>("[data-card-dock]");
    if (head === null || dock === null || head.offsetHeight === 0) return "";
    const d = dock.getBoundingClientRect();
    const top = d.top + dock.clientTop;
    const bottom = top + dock.clientHeight;
    const r = head.getBoundingClientRect();
    if (r.bottom <= top + 0.5 || r.top >= bottom - 0.5) return "";
    if (r.top >= top - 0.5 && r.bottom <= bottom + 0.5) {
      // In the area: wholly in sight, or wholly under what is held there.
      const at = (y: number) => {
        const hit = document.elementFromPoint(r.left + 4, y);
        return hit !== null && head.contains(hit);
      };
      const [upper, lower] = [at(r.top + 2), at(r.bottom - 2)];
      return upper === lower
        ? ""
        : `half under what is held: ${Math.round(r.top)}..${Math.round(r.bottom)}`;
    }
    return `cut: ${Math.round(r.top)}..${Math.round(r.bottom)} in ${Math.round(top)}..${Math.round(bottom)}`;
  });
}

/**
 * What of the pinned box is in sight while it is typed in, above the bar over
 * the keyboard: who it goes to (the "To" row, or the line it folds into), the
 * line being typed, and Send. Each is in sight only where it is drawn whole
 * inside the card's pinned area, above the bar, and is what a finger at its
 * middle touches: a held line drawn over the typed one hides it.
 */
async function writingSight(page: Page): Promise<{
  to: string;
  typed: string;
  send: string;
  shown: Record<string, unknown>;
}> {
  return page.evaluate(() => {
    const box = document.activeElement;
    if (!(box instanceof HTMLTextAreaElement))
      return { to: "no box focused", typed: "", send: "", shown: {} };
    const form = box.form as HTMLFormElement;
    const dock = form.closest("[data-card-dock]") as HTMLElement;
    const d = dock.getBoundingClientRect();
    const bar = document.querySelector('[data-testid="keyboard-bar"]');
    const top = d.top + dock.clientTop;
    const bottom = Math.min(
      top + dock.clientHeight,
      bar === null ? window.innerHeight : bar.getBoundingClientRect().top,
    );
    const drawn = (el: Element | null): el is HTMLElement =>
      el instanceof HTMLElement && el.offsetHeight > 0;
    const sight = (el: HTMLElement, y: number, x: number): string => {
      const r = el.getBoundingClientRect();
      if (r.top < top - 0.5 || r.bottom > bottom + 0.5)
        return `outside ${Math.round(top)}..${Math.round(bottom)}: ${Math.round(r.top)}..${Math.round(r.bottom)}`;
      const hit = document.elementFromPoint(x, y);
      return hit !== null && (el.contains(hit) || hit.contains(el))
        ? "in sight"
        : `covered by ${hit?.outerHTML.slice(0, 80)}`;
    };
    const row = form.querySelector("[data-composer-to]");
    const line = form.querySelector('[data-testid="composer-to-line"]');
    const who = drawn(row) ? row : drawn(line) ? line : null;
    const middle = (el: HTMLElement) => {
      const r = el.getBoundingClientRect();
      return sight(
        el,
        r.top + r.height / 2,
        r.left + Math.min(12, r.width / 2),
      );
    };
    const style = getComputedStyle(box);
    const b = box.getBoundingClientRect();
    const lh = Number.parseFloat(style.lineHeight);
    const lineTop = b.bottom - Number.parseFloat(style.paddingBottom) - lh;
    let typed = "in sight";
    if (lineTop < top - 0.5 || lineTop + lh > bottom + 0.5)
      typed = `outside ${Math.round(top)}..${Math.round(bottom)}: ${Math.round(lineTop)}..${Math.round(lineTop + lh)}`;
    else {
      const hit = document.elementFromPoint(b.left + 24, lineTop + lh / 2);
      if (hit !== box) typed = `covered by ${hit?.outerHTML.slice(0, 80)}`;
    }
    const send = form.querySelector(
      '[data-composer-send-row] button[type="submit"]',
    );
    return {
      to: who === null ? "not drawn" : middle(who),
      typed,
      send: drawn(send) ? middle(send) : "not drawn",
      shown: {
        area: [Math.round(top), Math.round(bottom)],
        who: who?.getAttribute("data-testid"),
        box: [Math.round(b.top), Math.round(b.bottom)],
        lineTop: Math.round(lineTop),
      },
    };
  });
}

/**
 * DL-641 on a phone held sideways: with the keyboard up, the strip above it
 * still shows who the comment goes to, the line being typed and Send, at two
 * lines and at nine, and who it goes to is the label line's one button, which
 * opens the same list.
 */
for (const size of [
  { width: 844, height: 390 },
  { width: 874, height: 402 },
  { width: 932, height: 430 },
]) {
  test(`card, sideways ${size.width}x${size.height}, keyboard up: who it goes to, the line being typed and Send stay in sight at 2 and 9 lines`, async ({
    page,
  }, info) => {
    phoneAndTabletOnly(info);
    const key = `e2e-bar-sideways-to-${info.project.name}-${size.width}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "backlog",
      title: "Sideways writing",
      body: "Minted by phone-keyboard-bar.spec.ts.",
    }) as { node_id: string };

    await page.setViewportSize(size);
    await page.addInitScript(fakeKeyboard);
    await page.goto("/kanban.html", { waitUntil: "load" });
    const opener = await boardTile(page, card.node_id);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    await mountPhoneHandling(page);
    await page.addScriptTag({
      type: "module",
      content:
        'import { mountTabBar } from "/tests/e2e/mount/tabBar.tsx"; mountTabBar(21);',
    });
    await addTheBar(page);
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox");

    await box.click();
    // Sideways, the keyboard takes about half the height.
    await showKeyboard(page, Math.round(size.height * 0.5));
    await expect(keysBar(page)).toBeVisible();
    const lines = (from: number, to: number) =>
      Array.from(
        { length: to - from + 1 },
        (_, i) => `${from + i === 1 ? "" : "\n"}Line ${from + i}`,
      ).join("");
    await page.keyboard.type(lines(1, 2));
    await transitionsDone(page);
    await picture(page, info, `sideways-${size.width}-to-2-lines`);
    const two = await writingSight(page);
    await page.keyboard.type(lines(3, 9));
    await transitionsDone(page);
    await picture(page, info, `sideways-${size.width}-to-9-lines`);
    const nine = await writingSight(page);
    const want = { to: "in sight", typed: "in sight", send: "in sight" };
    expect
      .soft(
        { to: two.to, typed: two.typed, send: two.send },
        `two lines: ${JSON.stringify(two.shown)}`,
      )
      .toEqual(want);
    expect(
      { to: nine.to, typed: nine.typed, send: nine.send },
      `nine lines: ${JSON.stringify(nine.shown)}`,
    ).toEqual(want);
    // Who it goes to is the line's one button, named with every name.
    const line = form.getByTestId("composer-to-line");
    await expect(line).toBeVisible();
    await expect(line).toHaveAttribute("aria-haspopup", "menu");
    const scan = await new AxeBuilder({ page })
      .include('[data-testid="kanban-comment-form"]')
      .withTags(WCAG_TAGS)
      .analyze();
    expect(scan.violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
  });
}

test("the terminal's Compose keeps the terminal's own keys, with no second bar", async ({
  page,
}, info) => {
  phoneAndTabletOnly(info);
  await installTauriShellBridge(page, BACKEND, KANBAN_ROUTES);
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
