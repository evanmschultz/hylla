import { BACKEND_URL } from "./backend";
import { clearCardDrafts } from "./board-drafts";
import { openCardHeader, openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { framePhoneShell } from "./fake-keyboard";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";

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
  // A draft outlives its test: the box starts empty only once it is cleared.
  await clearCardDrafts(page.request, card.id);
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
    // The pinned box's own area, which scrolls when the box and what is
    // under it outgrow it.
    const scroller = box.closest("[data-card-dock]")?.getBoundingClientRect();
    if (scroller === undefined) throw new Error("no pinned box area");
    const vv = window.visualViewport;
    if (vv === null) throw new Error("no visual viewport");
    // What shows of the screen: inside the box's area, above the keyboard.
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
          if (!send) return "no Send in the reply's form";
          const at = send.getBoundingClientRect();
          const scroller = box
            .closest("[data-card-dock]")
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
  // The card opens with its header and box folded (DL-605 item 3): the
  // person opens the box to answer.
  await expect(detail).toHaveAttribute("data-card-head", "hidden");
  await openPinnedBox(detail);
  const box = detail.getByRole("textbox", {
    name: `Your reply to: ${HEADLINE}`,
  });
  await question.getByRole("button", { name: /^Show full question/ }).click();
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
    const { detail, box } = await openOnPhone(page, card);

    // Opened by a press on its title, the header's column line runs clear of
    // the card's one ⋯ (DL-610 item 1).
    await openCardHeader(detail);
    await box.focus();
    const under = await detail.evaluate((panel) => {
      const actions = [
        ...panel.querySelectorAll("[data-card-actions] button"),
      ].filter((b) => b.getClientRects().length > 0);
      const words = [...panel.querySelectorAll("p")].find((p) =>
        p.textContent?.startsWith("In "),
      );
      if (actions.length === 0 || !words)
        return "no card actions or no column line";
      const range = document.createRange();
      range.selectNodeContents(words);
      const lines = [...range.getClientRects()];
      for (const action of actions) {
        const b = action.getBoundingClientRect();
        if (b.width === 0) return `${action.textContent} is not drawn`;
        const hit = lines.some(
          (r) =>
            Math.min(r.right, b.right) - Math.max(r.left, b.left) > 1 &&
            Math.min(r.bottom, b.bottom) - Math.max(r.top, b.top) > 1,
        );
        if (hit)
          return `"${words.textContent}" runs under ${action.textContent}`;
      }
      return "clear";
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
    // Each engine's phone project types on this one card.
    await clearCardDrafts(page.request, card.id);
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
    const title = detail.locator('[data-slot="card-title"]');
    // Lines of the title's words as drawn: its press is a finger tall
    // whatever the words take, so its box's height says nothing of them.
    const titleLines = () =>
      title.evaluate((el) => {
        const tops = new Set<number>();
        const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
        for (let n = walk.nextNode(); n !== null; n = walk.nextNode()) {
          const range = document.createRange();
          range.selectNodeContents(n);
          for (const r of range.getClientRects())
            if (r.width > 0) tops.add(Math.round(r.top));
        }
        return tops.size;
      });
    // The card opens folded, its title cut to one line (DL-607); opened by a
    // press on the title, the title wraps, as the case needs.
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    expect(await titleLines()).toBe(1);
    await openCardHeader(detail);
    await expect.poll(titleLines).toBeGreaterThanOrEqual(2);
    // The box opened and focused, which is what raises the keyboard.
    await openPinnedBox(detail);
    const box = detail.getByRole("textbox", {
      name: "Your reply to: Fjord or Lagom?",
    });
    await box.focus();

    await showKeyboard(page, Math.round(405 / 1.5));
    await expectLineShown(page, "on opening the keyboard");
    await expectSendShown(page, "Send on opening the keyboard");
    // The header stays as the person left it, open, until the line being
    // typed needs its room; then it folds to its one line and waits for the
    // keyboard to go. Either way the panel is named by its title.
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
      detail.getByRole("button", { name: "Send reply" }),
    ).toBeEnabled();
    await typeLines(page, true);
    await expect(detail).toHaveAttribute("data-card-tight", "");
    const routing = detail.getByRole("button", {
      name: "Change who gets this card",
      includeHidden: true,
    });
    await expect(routing).toBeHidden();
    await routing.evaluate((button: HTMLButtonElement) => button.focus());
    await expect(box).toBeFocused();
    await page.screenshot({
      path: testInfo.outputPath(
        `phone-typing-150-title-typed-${testInfo.project.name}.png`,
      ),
    });

    // Put away, everything the open header held is back: the whole title,
    // the column and the card's one ⋯, on the one bar after back (DL-607,
    // DL-610 item 1).
    await box.blur();
    await showKeyboard(page, 0);
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    await expect(detail.getByText(/^In /)).toBeVisible();
    await expect.poll(titleLines).toBeGreaterThanOrEqual(1.9);
    await expect(routing).toBeVisible();
    await routing.focus();
    await expect(routing).toBeFocused();
    await page.screenshot({
      path: testInfo.outputPath(
        `phone-typing-150-title-restored-${testInfo.project.name}.png`,
      ),
    });
    const headerKeys = detail.locator('[data-slot="card-header"] button');
    expect(
      await headerKeys.evaluateAll((keys) => {
        // What is read out: hidden words (a busy label) are not.
        const said = (n: Node): string =>
          n.nodeType === Node.TEXT_NODE
            ? (n.textContent ?? "")
            : n instanceof Element && n.getAttribute("aria-hidden") === "true"
              ? ""
              : [...n.childNodes].map(said).join("");
        return keys
          .filter((k) => k.getClientRects().length > 0)
          .map((k) => k.getAttribute("aria-label") ?? said(k).trim());
      }),
    ).toEqual([
      "Back",
      (await title.textContent()) ?? "",
      "Card actions",
      "Change who gets this card",
    ]);
    for (const key of await headerKeys.filter({ visible: true }).all())
      await expect(key).toBeInViewport();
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

    // A tap restores focus; the end-caret fixture below lets the last-line
    // oracle measure reveal without assuming native textarea hit placement.
    await box.blur();
    await showKeyboard(page, 0);
    await expect(page.locator("html")).toHaveAttribute(
      "data-keyboard",
      "closed",
    );
    await expect(page.getByTestId("kanban-card-detail")).toHaveAttribute(
      "data-card-head",
      "hidden",
    );
    const size = await box.boundingBox();
    if (size === null) throw new Error("the answer box is not laid out");
    // Restore focus clear of the rounded corner; selection is set below.
    await box.click({ position: { x: size.width - 24, y: size.height - 20 } });
    await expect(box).toBeFocused();
    await box.evaluate((element: HTMLTextAreaElement) =>
      element.setSelectionRange(element.value.length, element.value.length),
    );
    expect(
      await box.evaluate((element: HTMLTextAreaElement) => ({
        start: element.selectionStart,
        end: element.selectionEnd,
        length: element.value.length,
      })),
    ).toEqual({
      start: LINES.join("\n").length,
      end: LINES.join("\n").length,
      length: LINES.join("\n").length,
    });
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
    const header = detail.locator('[data-slot="card-header"]');
    const headerHeight = () =>
      header.evaluate((el) => el.getBoundingClientRect().height);
    const send = detail.getByRole("button", { name: "Send reply" });

    // The header opens folded to its one line, the title (DL-605 item 3), and
    // the box and its Send are in view, keyboard down.
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    await page.screenshot({
      path: testInfo.outputPath(
        `phone-landscape-card-${testInfo.project.name}.png`,
      ),
    });
    await expect(title).toBeVisible();
    const headerPx = await headerHeight();
    expect(headerPx, "the header takes one line").toBeLessThanOrEqual(52);
    await expect(box).toBeInViewport({ ratio: 1 });
    // Send whole on the glass and on top: inside the screen, inside the
    // pinned area that holds it, and what a finger there touches.
    const sendShown = await send.evaluate((el) => {
      const s = el.getBoundingClientRect();
      const dock = el.closest("[data-card-dock]")?.getBoundingClientRect();
      const hit = document.elementFromPoint(
        s.left + s.width / 2,
        s.top + s.height / 2,
      );
      return {
        inScreen: s.top >= 0 && s.bottom <= window.innerHeight,
        inDock:
          dock !== undefined && s.top >= dock.top && s.bottom <= dock.bottom,
        onTop: hit !== null && (el.contains(hit) || hit.contains(el)),
      };
    });
    expect(sendShown).toEqual({ inScreen: true, inDock: true, onTop: true });
    // A press on its title opens it whole, column and all, and folds it again.
    const press = detail.getByTestId("kanban-card-head-toggle");
    await press.click();
    await expect(column).toBeVisible();
    await press.click();
    await expect(detail).toHaveAttribute("data-card-head", "hidden");

    const STRIP = 126;
    await box.focus();
    await showKeyboard(page, viewport.width - STRIP);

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
    // The box's label line stays, and on it who the reply goes to (DL-641),
    // inside the strip.
    const who = detail.locator(
      'form [data-composer-head] [data-testid="composer-to-line"]',
    );
    await expect(who).toBeVisible();
    const whoAt = await who.evaluate((el) => {
      const r = el.getBoundingClientRect();
      return { top: r.top, bottom: r.bottom };
    });
    expect(whoAt.top, JSON.stringify(whoAt)).toBeGreaterThanOrEqual(0);
    expect(whoAt.bottom, JSON.stringify(whoAt)).toBeLessThanOrEqual(STRIP);
    await expectLineShown(page, "on opening the keyboard");

    await typeLines(page);
    await expect.poll(inStrip, { timeout: 3_000 }).toBe("shown");
    await expect
      .poll(() =>
        who.evaluate((el, strip) => {
          const r = el.getBoundingClientRect();
          return r.height > 0 && r.top >= 0 && r.bottom <= strip;
        }, STRIP),
      )
      .toBe(true);
    await expect(send).toBeEnabled();
    await page.screenshot({
      path: testInfo.outputPath(
        `phone-typing-landscape-strip-${testInfo.project.name}.png`,
      ),
    });

    // The keyboard put away: the header is back to its one line, and the
    // box is still in view with what was typed.
    await box.blur();
    await showKeyboard(page, 0);
    await expect.poll(headerHeight).toBe(headerPx);
    await expect(title).toBeVisible();
    // Grown to several lines, it scrolls inside its pinned area, in view.
    await expect(box).toBeInViewport();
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
    await expect(detail.locator("form [data-composer-head]")).toBeVisible();
    await expectLineShown(page, "on opening the keyboard");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
