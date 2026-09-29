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

async function typeLines(page: Page): Promise<void> {
  for (const [i, line] of LINES.entries()) {
    await page.keyboard.type(i === 0 ? line : `\n${line}`);
    await expectLineShown(page, `after line ${i + 1}`);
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
    await typeLines(page);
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
    const title = detail.locator('[data-slot="sheet-title"]');
    const remove = detail.getByRole("button", { name: /^Delete card/ });
    await expect(title).toBeVisible();
    await expect(remove).toBeVisible();
    const header = detail.locator('[data-slot="sheet-header"]');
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
    await expect(remove).toBeHidden();
    await expect(
      detail.getByRole("separator", { name: "Resize answer box" }),
    ).toBeHidden();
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
    await expect(remove).toBeVisible();
    await expect(box).toHaveValue(LINES.join("\n"));
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * A sideways iPad leaves about 320 pt above its keyboard: room for the
   * header and the box together, so the header stays.
   */
  test("landscape tablet: a strip with room for both keeps the header", async ({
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
    const remove = detail.getByRole("button", { name: /^Delete card/ });
    await showKeyboard(page, viewport.width - 320);
    await expect(page.locator("html")).toHaveAttribute("data-keyboard", "open");
    await expect(remove).toBeVisible();
    await expect(
      detail.getByRole("separator", { name: "Resize answer box" }),
    ).toBeVisible();
    await expectLineShown(page, "on opening the keyboard");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
