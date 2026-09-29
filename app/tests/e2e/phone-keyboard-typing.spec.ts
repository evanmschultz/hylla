import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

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

    // The card's column, a name with no space to wrap at, clear of Delete.
    const under = await detail.evaluate((panel) => {
      const del = [...panel.querySelectorAll("button")].find((b) =>
        b.textContent?.includes("Delete card"),
      );
      const words = [...panel.querySelectorAll("p")].find((p) =>
        p.textContent?.startsWith("In "),
      );
      if (!del || !words) return "no Delete or no column line";
      const b = del.getBoundingClientRect();
      const range = document.createRange();
      range.selectNodeContents(words);
      const hit = [...range.getClientRects()].some(
        (r) =>
          Math.min(r.right, b.right) - Math.max(r.left, b.left) > 1 &&
          Math.min(r.bottom, b.bottom) - Math.max(r.top, b.top) > 1,
      );
      return hit ? `"${words.textContent}" runs under Delete` : "clear";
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
});
