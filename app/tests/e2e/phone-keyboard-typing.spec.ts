import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { framePhoneShell } from "./fake-keyboard";

/**
 * Typing a board answer on the phone with the on-screen keyboard up, against
 * the LIVE devserver (HYLLA.md §9): the line being typed, and the line above
 * it, stay inside what the keyboard leaves showing, however many lines go in.
 *
 * The phone build's own page needs a paired desktop, so this runs the board
 * page and mounts the phone's keyboard handling on it exactly as the phone
 * entry does (`src/mobile/main.tsx`): `trackVisualViewport` on the document
 * root and `phoneInputs.css`. The card panel is the same component either way.
 *
 * No browser here raises a keyboard, so the visual viewport is replaced by one
 * the spec shrinks, which is what WebKit on iOS does when the keyboard opens:
 * the layout viewport keeps its height and only the visual one shortens.
 *
 * SEED CONTRACT — reads the long card `fixtures/e2e-seed-board.json` writes
 * for this project's size, and never sends, as `board-long-question.spec.ts`.
 */

const KANBAN_URL = "/kanban.html";
const HEADLINE = "Which way should long board questions be shown?";

interface FreeCard {
  id: string;
  questions: { answers: unknown[] }[];
}

async function longCard(page: Page, testInfo: TestInfo): Promise<FreeCard> {
  const viewport = testInfo.project.use.viewport;
  if (viewport == null) throw new Error("the project declares no viewport");
  const size = `${viewport.width}x${viewport.height}`;
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  const board = (await res.json()) as { free_cards: FreeCard[] };
  const card = board.free_cards.find(
    (c) => c.id.includes("/e2e-long-") && c.id.endsWith(`-${size}`),
  );
  if (card === undefined)
    throw new Error(
      `no long card seeded for ${size}; the devserver runs without --seed-board`,
    );
  expect(card.questions[0].answers, "the spec never answers it").toEqual([]);
  return card;
}

/** A visual viewport the spec can shorten, installed before the app loads. */
function fakeKeyboard(): void {
  const events = new EventTarget();
  let keyboard = 0;
  const vv = {
    get width() {
      return window.innerWidth;
    },
    get height() {
      return window.innerHeight - keyboard;
    },
    offsetTop: 0,
    offsetLeft: 0,
    pageTop: 0,
    pageLeft: 0,
    scale: 1,
    addEventListener: events.addEventListener.bind(events),
    removeEventListener: events.removeEventListener.bind(events),
  };
  Object.defineProperty(window, "visualViewport", {
    configurable: true,
    get: () => vv,
  });
  (window as unknown as { __keyboard: (px: number) => void }).__keyboard = (
    px,
  ) => {
    keyboard = px;
    events.dispatchEvent(new Event("resize"));
  };
}

async function showKeyboard(page: Page, px: number): Promise<void> {
  await page.evaluate((h) => {
    (window as unknown as { __keyboard: (px: number) => void }).__keyboard(h);
  }, px);
  await expect(page.locator("html")).toHaveAttribute(
    "data-keyboard",
    px > 120 ? "open" : "closed",
  );
}

/**
 * Where the line being typed sits, read from the box's own scroll geometry:
 * with the caret at the end of the text, its line is the last line of the
 * content. Independent of how the app finds the caret.
 */
async function lastLine(page: Page) {
  return page.evaluate(() => {
    const box = document.activeElement;
    if (!(box instanceof HTMLTextAreaElement))
      throw new Error("no box focused");
    if (box.selectionEnd !== box.value.length)
      throw new Error("the caret is not at the end of the text");
    const style = getComputedStyle(box);
    const line = Number.parseFloat(style.lineHeight);
    const rect = box.getBoundingClientRect();
    // The text's own height, from a copy with no height of its own: a box
    // taller than its text reports its box, not its text, as scrollHeight.
    const copy = box.cloneNode(false) as HTMLTextAreaElement;
    copy.removeAttribute("id");
    copy.value = box.value;
    Object.assign(copy.style, {
      position: "absolute",
      visibility: "hidden",
      height: "0px",
      minHeight: "0px",
      width: `${box.offsetWidth}px`,
    });
    box.after(copy);
    const textPx = copy.scrollHeight;
    copy.remove();
    const bottom =
      rect.top +
      box.clientTop +
      textPx -
      Number.parseFloat(style.paddingBottom) -
      box.scrollTop;
    const scroller = box
      .closest('[data-testid="kanban-card-body"]')
      ?.getBoundingClientRect();
    if (scroller === undefined) throw new Error("no scroller");
    const vv = window.visualViewport;
    if (vv === null) throw new Error("no visual viewport");
    // What shows of the screen: inside the panel's scroller, above the keyboard.
    const shownTop = Math.max(scroller.top, vv.offsetTop);
    const shownBottom = Math.min(scroller.bottom, vv.offsetTop + vv.height);
    // What shows of the box's own text, which scrolls inside it.
    const boxTop = rect.top + box.clientTop;
    const boxBottom = boxTop + box.clientHeight;
    const hit = document.elementFromPoint(
      rect.left + rect.width / 2,
      bottom - line / 2,
    );
    // The first line has no line above it: the text's own top bounds it.
    const textTop =
      rect.top +
      box.clientTop +
      Number.parseFloat(style.paddingTop) -
      box.scrollTop;
    return {
      top: Math.max(bottom - 2 * line, textTop),
      bottom,
      shownTop,
      shownBottom,
      boxTop,
      boxBottom,
      onBox: hit === box,
    };
  });
}

/**
 * The typed line and the one above it inside what shows of the screen AND
 * of the box's own text, and nothing drawn over the typed line. Polled: the
 * app follows the caret on the next frame.
 */
async function expectLineShown(page: Page, what: string): Promise<void> {
  await expect
    .poll(
      async () => {
        const at = await lastLine(page);
        if (at.bottom > at.boxBottom + 0.5)
          return `typed line hidden below the box's own scroll: ${JSON.stringify(at)}`;
        if (at.top < at.boxTop - 0.5)
          return `line above it hidden above the box's own scroll: ${JSON.stringify(at)}`;
        if (at.bottom > at.shownBottom + 0.5)
          return `typed line under the keyboard: ${JSON.stringify(at)}`;
        if (at.top < at.shownTop - 0.5)
          return `line above it cut off: ${JSON.stringify(at)}`;
        if (!at.onBox) return `typed line covered: ${JSON.stringify(at)}`;
        return "shown";
      },
      { message: what, timeout: 3_000 },
    )
    .toBe("shown");
}

/**
 * The answer's Send wholly inside what shows above the keyboard, and nothing
 * drawn over it: a Send under the keyboard's bar cannot be pressed until the
 * keyboard is put away.
 */
async function expectSendShown(page: Page, what: string): Promise<void> {
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const box = document.activeElement;
          if (!(box instanceof HTMLTextAreaElement)) return "no box focused";
          const send = box
            .closest("form")
            ?.querySelector<HTMLButtonElement>('button[type="submit"]');
          if (!send) return "no Send in the answer's form";
          const at = send.getBoundingClientRect();
          const scroller = box
            .closest('[data-testid="kanban-card-body"]')
            ?.getBoundingClientRect();
          const vv = window.visualViewport;
          if (!scroller || !vv) return "no scroller or visual viewport";
          const top = Math.max(scroller.top, vv.offsetTop);
          const bottom = Math.min(scroller.bottom, vv.offsetTop + vv.height);
          const form = box.closest("form");
          const where = JSON.stringify({
            send: [at.top, at.bottom],
            shown: [top, bottom],
            scroller: [scroller.top, scroller.bottom],
            box: [
              box.getBoundingClientRect().top,
              box.getBoundingClientRect().bottom,
            ],
            form: form ? getComputedStyle(form).position : null,
          });
          if (at.bottom > bottom + 0.5)
            return `Send under the keyboard: ${where}`;
          if (at.top < top - 0.5) return `Send above what shows: ${where}`;
          const hit = document.elementFromPoint(
            at.left + at.width / 2,
            at.top + at.height / 2,
          );
          // A disabled Send takes no pointer, so the point then finds what
          // holds it; anything else there is drawn over it.
          if (hit === null || !(send.contains(hit) || hit.contains(send)))
            return `Send covered by ${hit?.outerHTML.slice(0, 80)}: ${where}`;
          return "shown";
        }),
      { message: what, timeout: 3_000 },
    )
    .toBe("shown");
}

async function openOnPhone(page: Page, card: FreeCard) {
  await page.addInitScript(fakeKeyboard);
  await page.goto(KANBAN_URL);
  const opener = page.locator(`[data-board-card-id="${card.id}"]`);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  // Mounted as the phone entry mounts it; Vite serves the modules as source.
  // After the card opens: the board page scrolls its document to reach a
  // card, and the phone's handling holds the document still, as the phone's
  // fixed shell needs.
  await page.addScriptTag({
    type: "module",
    content: [
      'import "/src/mobile/phoneInputs.css";',
      'import { trackVisualViewport } from "/src/mobile/viewport.ts";',
      "trackVisualViewport(document.documentElement);",
    ].join("\n"),
  });
  await framePhoneShell(page);
  await expect(page.locator("html")).toHaveAttribute("data-keyboard", "closed");
  const detail = page.getByTestId("kanban-card-detail");
  const question = detail.getByRole("listitem", { name: HEADLINE });
  const box = question.getByRole("textbox", {
    name: `Your answer to: ${HEADLINE}`,
  });
  await expect(box).toBeFocused();
  await question.getByText("Show full question").click();
  await box.focus();
  return { detail, box };
}

const LINES = [
  "B, with a note.",
  "The box has to follow the typing.",
  "Every line I add should stay in sight.",
  "Even past the fourth line of the box,",
  "and past the point where it stops growing,",
  "and on down to the eighth line,",
  "and the ninth,",
  "and this, the last one.",
];

/**
 * A phone keyboard's height: a little under half the screen upright, about
 * half of it sideways.
 */
function keyboardFor(size: { width: number; height: number }): number {
  return Math.round(size.height * (size.height > size.width ? 0.45 : 0.5));
}

async function typeLines(page: Page, send = false): Promise<void> {
  for (const [i, line] of LINES.entries()) {
    await page.keyboard.type(i === 0 ? line : `\n${line}`);
    await expectLineShown(page, `after line ${i + 1}`);
    if (send) await expectSendShown(page, `Send after line ${i + 1}`);
  }
}

test.describe("typing on the phone with the keyboard up (live devserver)", () => {
  test("the line being typed stays above the keyboard", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    const { detail, box } = await openOnPhone(page, card);
    const height = page.viewportSize()?.height ?? 0;

    // A phone keyboard takes a little under half the screen, portrait.
    await showKeyboard(page, Math.round(height * 0.45));
    await expect(detail).toHaveCSS(
      "height",
      `${height - Math.round(height * 0.45)}px`,
    );
    await expectLineShown(page, "on opening the keyboard");
    await expectSendShown(page, "Send on opening the keyboard");
    await typeLines(page, true);
    await expect(box).toHaveValue(LINES.join("\n"));
    await page.screenshot({
      path: testInfo.outputPath(`phone-typing-${testInfo.project.name}.png`),
    });

    // Scrolled back up to re-read the question, the next key typed brings
    // the line being typed back into sight.
    await detail.getByTestId("kanban-card-body").evaluate((el) => {
      el.scrollTop = 0;
    });
    await page.keyboard.type(" More.");
    await expectLineShown(page, "typing after scrolling up to read");

    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * The iPhone 17 Pro where Send was seen under the keyboard's bar: 402 x 874
   * points, its keyboard with the bar above it 405 points tall. The phone
   * zooms by laying the page out `1/zoom` as wide and tall and scaling it up,
   * so 150% is this page at two thirds of the screen's size.
   */
  test("on an iPhone at 150%, the line being typed and Send both stay above the keyboard", async ({
    page,
  }, testInfo) => {
    test.skip(
      !testInfo.project.name.endsWith("375x667"),
      "sets its own phone size; one project per engine runs it",
    );
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    const zoomed = {
      width: Math.round(402 / 1.5),
      height: Math.round(874 / 1.5),
    };
    await page.setViewportSize(zoomed);
    const { detail } = await openOnPhone(page, card);

    // The card's column line clear of Back, the one control in the header.
    const under = await detail.evaluate((panel) => {
      const del = panel.querySelector('[data-testid="kanban-card-back"]');
      const words = [...panel.querySelectorAll("p")].find((p) =>
        p.textContent?.startsWith("In "),
      );
      if (!del || !words) return "no Back or no column line";
      const b = del.getBoundingClientRect();
      const range = document.createRange();
      range.selectNodeContents(words);
      const hit = [...range.getClientRects()].some(
        (r) =>
          Math.min(r.right, b.right) - Math.max(r.left, b.left) > 1 &&
          Math.min(r.bottom, b.bottom) - Math.max(r.top, b.top) > 1,
      );
      return hit ? `"${words.textContent}" runs under Back` : "clear";
    });
    expect(under).toBe("clear");

    await showKeyboard(page, Math.round(405 / 1.5));
    await expectLineShown(page, "on opening the keyboard");
    await expectSendShown(page, "Send on opening the keyboard");
    await typeLines(page, true);
    await page.screenshot({
      path: testInfo.outputPath(
        `phone-typing-150-${testInfo.project.name}.png`,
      ),
    });
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * The same iPhone at 150%, on a card whose title wraps to two lines and
   * whose question is one line: the header then takes most of what the
   * keyboard leaves, and a one-line question gives the body nothing to scroll
   * Send up with. Send was seen under the keyboard's bar until the box grew.
   */
  test("on an iPhone at 150%, a card whose title wraps still shows Send above the keyboard", async ({
    page,
  }, testInfo) => {
    test.skip(
      !testInfo.project.name.endsWith("375x667"),
      "sets its own phone size; one project per engine runs it",
    );
    const errors = collectBrowserErrors(page);
    const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
    expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
    const card = (
      (await res.json()) as { free_cards: FreeCard[] }
    ).free_cards.find((c) => c.id.endsWith("/e2e-shorttall-mobile-375x667"));
    if (card === undefined)
      throw new Error("no short-question card seeded; run with --seed-board");
    expect(card.questions[0].answers, "the spec never answers it").toEqual([]);
    await page.setViewportSize({
      width: Math.round(402 / 1.5),
      height: Math.round(874 / 1.5),
    });
    await page.addInitScript(fakeKeyboard);
    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.id}"]`);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    await page.addScriptTag({
      type: "module",
      content: [
        'import "/src/mobile/phoneInputs.css";',
        'import { trackVisualViewport } from "/src/mobile/viewport.ts";',
        "trackVisualViewport(document.documentElement);",
      ].join("\n"),
    });
    await framePhoneShell(page);
    await expect(page.locator("html")).toHaveAttribute(
      "data-keyboard",
      "closed",
    );
    const detail = page.getByTestId("kanban-card-detail");
    const box = detail.getByRole("textbox", {
      name: "Your answer to: Fjord or Lagom?",
    });
    // The box takes focus on opening, which is what raises the keyboard.
    await expect(box).toBeFocused();
    const title = detail.locator('[data-slot="card-title"]');
    const lines = await title.evaluate(
      (el) =>
        el.getBoundingClientRect().height /
        Number.parseFloat(getComputedStyle(el).lineHeight),
    );
    expect(lines, "the title wraps, as the case needs").toBeGreaterThanOrEqual(
      1.9,
    );

    await showKeyboard(page, Math.round(405 / 1.5));
    await expectLineShown(page, "on opening the keyboard");
    await expectSendShown(page, "Send on opening the keyboard");
    // The header folds to its one line while the answer is typed, and waits
    // for the keyboard to go. The panel is still named by its title.
    const titleLines = () =>
      title.evaluate(
        (el) =>
          el.getBoundingClientRect().height /
          Number.parseFloat(getComputedStyle(el).lineHeight),
      );
    const header = detail.locator('[data-slot="card-header"]');
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    expect(
      await header.evaluate((el) => el.getBoundingClientRect().height),
    ).toBeLessThanOrEqual(52);
    await expect(title).toBeAttached();
    await expect(detail).toHaveAccessibleName(
      (await title.textContent()) ?? "",
    );
    await page.screenshot({
      path: testInfo.outputPath(
        `phone-typing-150-title-open-${testInfo.project.name}.png`,
      ),
    });
    await page.keyboard.type("Fjord.");
    await expectLineShown(page, "after one line");
    await expectSendShown(page, "Send after one line");
    await expect(
      detail.getByRole("button", { name: "Send answer" }),
    ).toBeEnabled();
    await typeLines(page, true);
    await page.screenshot({
      path: testInfo.outputPath(
        `phone-typing-150-title-typed-${testInfo.project.name}.png`,
      ),
    });

    // Put away, everything the header held is back: the whole title, the
    // column and the one card actions control. No lone Delete is anywhere.
    await box.blur();
    await showKeyboard(page, 0);
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    await expect(detail.getByText(/^In /)).toBeVisible();
    await expect.poll(titleLines).toBeGreaterThanOrEqual(1.9);
    await expect(detail.getByRole("button", { name: /delete/i })).toHaveCount(
      0,
    );
    const headerKeys = detail.locator('[data-slot="card-header"] button');
    await expect(headerKeys).toHaveCount(3);
    await expect(headerKeys.nth(0)).toHaveAccessibleName("Back to board");
    await expect(headerKeys.nth(1)).toHaveAccessibleName("Card actions");
    await expect(headerKeys.nth(2)).toHaveAccessibleName("Hide header");
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * Upright on a zoomed phone the keyboard can leave the panel as short as a
   * sideways strip, but a column far narrower. The box keeps the panel's
   * width, with Send under it, before and after typing: side by side, Send
   * squeezed the box to a sliver.
   *
   * Sizes are points over the zoom. An iPhone SE is 375 x 667 with a 304 pt
   * keyboard (keys, suggestions and the form bar); an iPhone 17 Pro is
   * 402 x 874 with 405 pt.
   */
  for (const phone of [
    { name: "iPhone SE at 150%", w: 375, h: 667, kb: 304, zoom: 1.5 },
    { name: "iPhone 17 Pro at 200%", w: 402, h: 874, kb: 405, zoom: 2 },
  ]) {
    test(`upright on an ${phone.name}, the answer box keeps the panel's width with Send under it`, async ({
      page,
    }, testInfo) => {
      test.skip(
        !testInfo.project.name.endsWith("375x667"),
        "sets its own phone size; one project per engine runs it",
      );
      const errors = collectBrowserErrors(page);
      const card = await longCard(page, testInfo);
      await page.setViewportSize({
        width: Math.round(phone.w / phone.zoom),
        height: Math.round(phone.h / phone.zoom),
      });
      const { detail } = await openOnPhone(page, card);
      const keyboard = Math.round(phone.kb / phone.zoom);
      await showKeyboard(page, keyboard);
      expect(
        await detail.evaluate((el) => el.getBoundingClientRect().height),
        "short enough that a height-only rule reads it as sideways",
      ).toBeLessThanOrEqual(260);

      /** The box's width against its form's, and Send's place against it. */
      const layout = () =>
        page.evaluate(() => {
          const box = document.activeElement;
          if (!(box instanceof HTMLTextAreaElement)) return "no box focused";
          const form = box.form;
          const send = form?.querySelector('[type="submit"]');
          if (!form || !(send instanceof HTMLElement)) return "no Send";
          const b = box.getBoundingClientRect();
          const s = send.getBoundingClientRect();
          const inner =
            form.clientWidth -
            Number.parseFloat(getComputedStyle(form).paddingLeft) -
            Number.parseFloat(getComputedStyle(form).paddingRight);
          if (b.width < inner - 1)
            return `box ${b.width}px wide in a ${inner}px form`;
          if (s.top < b.bottom - 0.5)
            return `Send beside the box: box ${b.top}..${b.bottom}, Send ${s.top}..${s.bottom}`;
          return "full width, Send under";
        });

      await expect
        .poll(layout, { timeout: 3_000 })
        .toBe("full width, Send under");
      await expectLineShown(page, "on opening the keyboard");
      // Nothing in the card reaches past it: a label placed out of sight
      // against the card, far down a long question, made the whole board
      // page scroll, and the keyboard's reveal then scrolled the card off.
      expect(
        await page.evaluate(() => {
          const root = document.querySelector("[data-board-page]");
          return root === null ? -1 : root.scrollHeight - root.clientHeight;
        }),
        "the board page holding a card has nothing to scroll",
      ).toBeLessThanOrEqual(1);
      await expectSendShown(page, "Send on opening the keyboard");
      await page.keyboard.type("Fjord");
      await expect
        .poll(layout, { timeout: 3_000 })
        .toBe("full width, Send under");
      await expectLineShown(page, "after one word");
      await expectSendShown(page, "Send after one word");
      await typeLines(page, true);
      await expect
        .poll(layout, { timeout: 3_000 })
        .toBe("full width, Send under");
      await page.screenshot({
        path: testInfo.outputPath(
          `phone-typing-upright-${phone.zoom * 100}-${testInfo.project.name}.png`,
        ),
      });
      await expect(page.locator('[role="alert"]')).toHaveCount(0);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }

  /**
   * The header opened by its arrow while an answer is typed. On the phone the
   * board's own heading came back with it, and the strip left between the
   * header and the keyboard showed half of the box and no Send.
   *
   * The stand-in keyboard here is everything the phone app puts between the
   * board and the bottom of the screen and above it: on an iPhone SE the board
   * gets 247 pt (the phone's header ends at 108 pt, the bar over the keyboard
   * starts at 355 pt). The 320 pt screen, a zoomed phone, keeps the same share.
   * The 402 pt one is an iPhone 17 Pro: 336 pt between the same two edges.
   */
  for (const phone of [
    { w: 402, h: 874, board: 336 },
    { w: 375, h: 667, board: 247 },
    { w: 320, h: 568, board: 210 },
  ]) {
    test(`at ${phone.w} wide, the header opened while typing keeps the board's heading away and Send shown`, async ({
      page,
    }, testInfo) => {
      test.skip(
        !testInfo.project.name.endsWith("375x667"),
        "sets its own phone size; one project per engine runs it",
      );
      const errors = collectBrowserErrors(page);
      const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
      expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
      const card = (
        (await res.json()) as { free_cards: FreeCard[] }
      ).free_cards.find((c) => c.id.endsWith("/e2e-shorttall-mobile-375x667"));
      if (card === undefined)
        throw new Error("no short-question card seeded; run with --seed-board");
      expect(card.questions[0].answers, "the spec never answers it").toEqual(
        [],
      );
      await page.setViewportSize({ width: phone.w, height: phone.h });
      await page.addInitScript(fakeKeyboard);
      await page.goto(KANBAN_URL);
      const opener = page.locator(`[data-board-card-id="${card.id}"]`);
      await expect(opener).toBeVisible({ timeout: 30_000 });
      await opener.click();
      await page.addScriptTag({
        type: "module",
        content: [
          'import "/src/mobile/phoneInputs.css";',
          'import { trackVisualViewport } from "/src/mobile/viewport.ts";',
          "trackVisualViewport(document.documentElement);",
        ].join("\n"),
      });
      await framePhoneShell(page);
      const detail = page.getByTestId("kanban-card-detail");
      const box = detail.getByRole("textbox", {
        name: "Your answer to: Fjord or Lagom?",
      });
      await expect(box).toBeFocused();
      await showKeyboard(page, phone.h - phone.board);
      await page.keyboard.type("Fjord.");
      await expect(detail).toHaveAttribute("data-card-head", "hidden");
      await expectSendShown(page, "Send with the header folded");

      await detail.getByRole("button", { name: "Show header" }).click();
      await expect(detail).toHaveAttribute("data-card-head", "shown");
      await expect(box).toBeFocused();
      await expect(
        detail.getByRole("button", { name: "Back to board" }),
      ).toBeInViewport({ ratio: 1 });
      await page.screenshot({
        path: testInfo.outputPath(
          `phone-typing-header-open-${phone.w}-${testInfo.project.name}.png`,
        ),
      });

      // The board's heading stays away while a card is typed into: it is
      // clipped to nothing, and still read out.
      const heading = page.getByRole("heading", { level: 1, name: "Board" });
      await expect(heading).toHaveCount(1);
      expect(
        await heading.evaluate(
          (el) => el.closest("header")?.getBoundingClientRect().height ?? -1,
        ),
        "the board's heading takes no room",
      ).toBeLessThanOrEqual(1);
      expect(
        await detail.evaluate(
          (el) =>
            el.getBoundingClientRect().top -
            (el.parentElement?.getBoundingClientRect().top ?? 0),
        ),
        "nothing of the board's page sits above the card",
      ).toBeLessThanOrEqual(0.5);
      await expectSendShown(page, "Send with the header opened");
      await expectLineShown(
        page,
        "the line being typed with the header opened",
      );

      // The smaller phones leave the card tight: the header keeps one row for
      // Back and Card actions, which still has a finger's size and its name.
      const tight = await detail.evaluate(
        (el) => (el as HTMLElement).dataset.cardTight !== undefined,
      );
      if (phone.w < 402)
        expect(tight, "tight on the smaller phones, so the case is run").toBe(
          true,
        );
      const actions = detail.getByRole("button", { name: "Card actions" });
      await expect(actions).toBeInViewport({ ratio: 1 });
      const actionsBox = await actions.boundingBox();
      expect(actionsBox?.width ?? 0).toBeGreaterThanOrEqual(44);
      expect(actionsBox?.height ?? 0).toBeGreaterThanOrEqual(44);
      if (tight) {
        const backBox = await detail
          .getByRole("button", { name: "Back to board" })
          .boundingBox();
        const middle = (b: typeof backBox) => (b ? b.y + b.height / 2 : NaN);
        expect(
          Math.abs(middle(actionsBox) - middle(backBox)),
          "on Back's row",
        ).toBeLessThanOrEqual(1);
      }
      // The box's own label is whole where any of it shows: never a line cut
      // through the middle at the scroller's edge.
      const label = await box.evaluate((el) => {
        const named = (el as HTMLTextAreaElement).labels?.[0];
        const scroller = el
          .closest('[data-testid="kanban-card-body"]')
          ?.getBoundingClientRect();
        if (!named || !scroller) return "no label or no scroller";
        const at = named.getBoundingClientRect();
        if (at.height === 0 || at.bottom <= scroller.top) return "away";
        if (at.top < scroller.top - 0.5)
          return `cut at the top: ${at.top} < ${scroller.top}`;
        return "whole";
      });
      expect(["whole", "away"], label).toContain(label);

      // Typed on, Send still shows.
      await page.keyboard.type(" Lagom.");
      await expectSendShown(page, "Send after typing with the header opened");
      await expect(page.locator('[role="alert"]')).toHaveCount(0);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }

  /**
   * Card actions opened while an answer is typed with the header open. On the
   * phone the field loses focus, the keyboard goes away, and the card is no
   * longer tight, so Card actions moves from Back's row to its own. The menu
   * follows it there and opens from one of its edges, never pushed against
   * the screen's edge apart from its button. Closed, the box takes the
   * keyboard again as before.
   *
   * Sizes as the header-open case above.
   */
  for (const phone of [
    { w: 375, h: 667, board: 247 },
    { w: 320, h: 568, board: 210 },
  ]) {
    test(`at ${phone.w} wide, Card actions opened while typing lines its menu up with the button after the keyboard goes`, async ({
      page,
    }, testInfo) => {
      test.skip(
        !testInfo.project.name.endsWith("375x667"),
        "sets its own phone size; one project per engine runs it",
      );
      const errors = collectBrowserErrors(page);
      const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
      expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
      const card = (
        (await res.json()) as { free_cards: FreeCard[] }
      ).free_cards.find((c) => c.id.endsWith("/e2e-shorttall-mobile-375x667"));
      if (card === undefined)
        throw new Error("no short-question card seeded; run with --seed-board");
      await page.setViewportSize({ width: phone.w, height: phone.h });
      await page.addInitScript(fakeKeyboard);
      await page.goto(KANBAN_URL);
      const opener = page.locator(`[data-board-card-id="${card.id}"]`);
      await expect(opener).toBeVisible({ timeout: 30_000 });
      await opener.click();
      await page.addScriptTag({
        type: "module",
        content: [
          'import "/src/mobile/phoneInputs.css";',
          'import { trackVisualViewport } from "/src/mobile/viewport.ts";',
          "trackVisualViewport(document.documentElement);",
        ].join("\n"),
      });
      await framePhoneShell(page);
      const detail = page.getByTestId("kanban-card-detail");
      const box = detail.getByRole("textbox", {
        name: "Your answer to: Fjord or Lagom?",
      });
      await expect(box).toBeFocused();
      await showKeyboard(page, phone.h - phone.board);
      await page.keyboard.type("Fjord.");
      await detail.getByRole("button", { name: "Show header" }).click();
      await expect(detail).toHaveAttribute("data-card-head", "shown");
      await expectSendShown(page, "Send with the header open");

      // The menu opened from the typing state: the keyboard goes away, as
      // the phone's does when focus leaves the field.
      const trigger = detail.getByTestId("kanban-card-actions");
      await trigger.click();
      await showKeyboard(page, 0);
      const menu = page.getByTestId("kanban-card-actions-menu");
      await expect(menu).toBeVisible();
      // Settled, not finished: a transition cut short by the next one rejects
      // its `finished`, and the menu still comes to rest.
      await page.evaluate(() =>
        Promise.allSettled(document.getAnimations().map((a) => a.finished)),
      );
      // Polled: the menu follows its button on the frame after it moves.
      const placed = async () => {
        const at = await menu.boundingBox();
        const button = await trigger.boundingBox();
        if (at === null || button === null) return "not laid out";
        const where = JSON.stringify({ at, button });
        if (at.x < 7.5) return `inside the left margin ${where}`;
        if (at.x + at.width > phone.w - 7.5)
          return `inside the right margin ${where}`;
        const lined = Math.min(
          Math.abs(at.x - button.x),
          Math.abs(at.x + at.width - (button.x + button.width)),
          Math.abs(at.x + at.width / 2 - (button.x + button.width / 2)),
        );
        if (lined > 1)
          return `off every edge and the middle of its button ${where}`;
        return "lined up";
      };
      await expect
        .poll(placed, { message: "menu beside its button", timeout: 3_000 })
        .toBe("lined up");
      await page.screenshot({
        path: testInfo.outputPath(
          `phone-card-actions-after-keyboard-${phone.w}-${testInfo.project.name}.png`,
        ),
      });
      await page.keyboard.press("Escape");
      await expect(menu).toHaveCount(0);

      // Back into the box: the keyboard comes up again.
      await box.click();
      await expect(box).toBeFocused();
      await showKeyboard(page, phone.h - phone.board);
      // The caret to the end as a tap past the text puts it, not by End: in
      // Chromium, End with the caret already there scrolls the card to its
      // end, which no phone keyboard sends.
      await box.evaluate((el: HTMLTextAreaElement) =>
        el.setSelectionRange(el.value.length, el.value.length),
      );
      await page.keyboard.type(" Lagom.");
      await page.screenshot({
        path: testInfo.outputPath(
          `phone-card-actions-refocus-${phone.w}-${testInfo.project.name}.png`,
        ),
      });
      const heading = page.getByRole("heading", { level: 1, name: "Board" });
      expect(
        await heading.evaluate(
          (el) => el.closest("header")?.getBoundingClientRect().height ?? -1,
        ),
        "the board's heading takes no room after the box is focused again",
      ).toBeLessThanOrEqual(1);
      await expectSendShown(page, "Send after the box is focused again");
      await expectLineShown(
        page,
        "the typed line after the box is focused again",
      );
      await expect(page.locator('[role="alert"]')).toHaveCount(0);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }

  test("the keyboard put away and brought back, and the phone turned both ways, still show the line being typed", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    const viewport = testInfo.project.use.viewport;
    if (viewport == null) throw new Error("no viewport");
    const { box } = await openOnPhone(page, card);
    const shot = (step: string) =>
      page.screenshot({
        path: testInfo.outputPath(
          `phone-typing-${step}-${testInfo.project.name}.png`,
        ),
      });

    await showKeyboard(page, keyboardFor(viewport));
    await typeLines(page);

    // Put away, then brought back by a tap at the end of the answer.
    await box.blur();
    await showKeyboard(page, 0);
    // The header, and the board page's padding with it, come back a frame
    // after the keyboard goes, which narrows the box: measured once settled.
    await expect(page.getByTestId("kanban-card-detail")).toHaveAttribute(
      "data-card-head",
      "shown",
    );
    const size = await box.boundingBox();
    if (size === null) throw new Error("the answer box is not laid out");
    // On the last line shown, past its end, clear of the rounded corner.
    await box.click({ position: { x: size.width - 24, y: size.height - 20 } });
    await expect(box).toBeFocused();
    await showKeyboard(page, keyboardFor(viewport));
    await expectLineShown(page, "the keyboard brought back by a tap");
    await shot("reopened");

    // Turned, with the keyboard up: the text re-wraps inside the box.
    const turned = { width: viewport.height, height: viewport.width };
    await page.setViewportSize(turned);
    await showKeyboard(page, keyboardFor(turned));
    await expectLineShown(page, "turned");
    await shot("turned");

    // And back: the narrower box wraps to more lines than the scroll it kept.
    await page.setViewportSize(viewport);
    await showKeyboard(page, keyboardFor(viewport));
    await expectLineShown(page, "turned back");
    await shot("turned-back");

    await expect(box).toHaveValue(LINES.join("\n"));
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("landscape: the line being typed still shows in the strip above the keyboard", async ({
    page,
  }, testInfo) => {
    const viewport = testInfo.project.use.viewport;
    test.skip(
      viewport == null || viewport.width >= viewport.height,
      "turned sideways only where the project is portrait",
    );
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    if (viewport == null) throw new Error("no viewport");
    await page.setViewportSize({
      width: viewport.height,
      height: viewport.width,
    });
    await openOnPhone(page, card);
    // Sideways, the keyboard takes about half the height.
    await showKeyboard(page, Math.round(viewport.width * 0.5));
    await expectLineShown(page, "on opening the keyboard");
    await typeLines(page);
    await page.screenshot({
      path: testInfo.outputPath(
        `phone-typing-landscape-${testInfo.project.name}.png`,
      ),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * Sideways on an iPhone, Safari's visual viewport measured 62 pt with the
   * keyboard up, under a 64 pt toolbar the app does not have: about 126 pt in
   * the app, less than the card's header alone takes.
   * The header gives way while the keyboard is up, so the box, the line
   * being typed and Send all show in that strip, and it comes back after.
   */
  test("landscape phone: a strip shorter than the header still shows the box and its Send", async ({
    page,
  }, testInfo) => {
    const viewport = testInfo.project.use.viewport;
    test.skip(
      viewport == null ||
        viewport.width >= viewport.height ||
        viewport.width > 500,
      "a phone held sideways only",
    );
    if (viewport == null) throw new Error("no viewport");
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    await page.setViewportSize({
      width: viewport.height,
      height: viewport.width,
    });
    const { detail, box } = await openOnPhone(page, card);
    const title = detail.locator('[data-slot="card-title"]');
    const column = detail.locator('[data-slot="card-description"]');
    await expect(title).toBeVisible();
    await expect(column).toBeVisible();
    const header = detail.locator('[data-slot="card-header"]');
    const headerHeight = () =>
      header.evaluate((el) => el.getBoundingClientRect().height);
    const headerPx = await headerHeight();

    const STRIP = 126;
    expect(headerPx, "the header alone fills the strip").toBeGreaterThan(
      STRIP / 2,
    );
    await showKeyboard(page, viewport.width - STRIP);
    const send = detail.getByRole("button", { name: "Send answer" });

    /** Box and Send both wholly inside the strip, nothing drawn over Send. */
    const inStrip = async (): Promise<string> =>
      page.evaluate(
        ({ strip }) => {
          const box = document.activeElement;
          if (!(box instanceof HTMLTextAreaElement)) return "no box focused";
          const send = box.form?.querySelector('[type="submit"]');
          if (!(send instanceof HTMLElement)) return "no Send";
          const b = box.getBoundingClientRect();
          const s = send.getBoundingClientRect();
          if (b.top < 0 || b.bottom > strip)
            return `box outside the strip: ${b.top}..${b.bottom}`;
          if (s.top < 0 || s.bottom > strip)
            return `Send outside the strip: ${s.top}..${s.bottom}`;
          const hit = document.elementFromPoint(
            s.left + s.width / 2,
            s.top + s.height / 2,
          );
          // A disabled Send takes no pointer, so the hit falls through to
          // what holds it; anything drawn over it holds nothing of it.
          if (hit === null || !(send.contains(hit) || hit.contains(send)))
            return `Send covered by ${hit?.outerHTML.slice(0, 80)}`;
          return "shown";
        },
        { strip: STRIP },
      );

    await expect.poll(inStrip, { timeout: 3_000 }).toBe("shown");
    // Out of sight but still read out: the title names the panel.
    expect(await headerHeight()).toBeLessThanOrEqual(1);
    await expect(title).toBeAttached();
    await expect(detail).toHaveAccessibleName(
      (await title.textContent()) ?? "",
    );
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    await expect(detail.locator('form > [data-slot="label"]')).toBeHidden();
    await expectLineShown(page, "on opening the keyboard");

    await typeLines(page);
    await expect.poll(inStrip, { timeout: 3_000 }).toBe("shown");
    await expect(send).toBeEnabled();
    await page.screenshot({
      path: testInfo.outputPath(
        `phone-typing-landscape-strip-${testInfo.project.name}.png`,
      ),
    });

    // The keyboard put away: the header is back, whole.
    await box.blur();
    await showKeyboard(page, 0);
    await expect.poll(headerHeight).toBe(headerPx);
    await expect(column).toBeVisible();
    await expect(box).toHaveValue(LINES.join("\n"));
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * A sideways iPad leaves about 320 pt above its keyboard. The header still
   * gives its room to the question while the answer is typed, and the answer
   * box keeps its label: the strip is not short enough to drop it.
   */
  test("landscape tablet: the header gives way and the answer box keeps its label", async ({
    page,
  }, testInfo) => {
    const viewport = testInfo.project.use.viewport;
    test.skip(
      viewport == null ||
        viewport.width >= viewport.height ||
        viewport.width <= 500,
      "a tablet held sideways only",
    );
    if (viewport == null) throw new Error("no viewport");
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    await page.setViewportSize({
      width: viewport.height,
      height: viewport.width,
    });
    const { detail } = await openOnPhone(page, card);
    await showKeyboard(page, viewport.width - 320);
    await expect(page.locator("html")).toHaveAttribute("data-keyboard", "open");
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    await expect(detail.locator('form > [data-slot="label"]')).toBeVisible();
    await expectLineShown(page, "on opening the keyboard");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
