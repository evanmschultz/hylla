import {
  expect,
  type Locator,
  type Page,
  type TestInfo,
  test,
} from "@playwright/test";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

/**
 * A long board question read and replied to, against the LIVE devserver
 * (HYLLA.md §9): the reply box is pinned under the thread, never over it, so
 * it stays in view however far the question scrolls (DL-546 item 2); it
 * starts at one line and stops at six, typing never moves what the reader is
 * looking at, and a short window still shows the question.
 *
 * Runs in Chromium and in WebKit, the engine the desktop app renders with:
 * WebKit pulls a scroll position back the moment its scroller shortens, where
 * Chromium may not.
 *
 * SEED CONTRACT — `fixtures/e2e-seed-board.json` writes one card per viewport
 * size keyed `e2e-long-<device>-<width>x<height>`, holding ONE long question.
 * This spec only reads it and never answers, so every engine at that size, and
 * a retry, finds the same card.
 */

const KANBAN_URL = "/kanban.html";
const HEADLINE = "Which way should long board questions be shown?";
/** The last line of the seeded question. */
const LAST_LINE = "B: the answer box stays in reach";
/** The most lines the reply box grows to (`COMPOSER_MAX_LINES`). */
const MAX_LINES = 6;

interface FreeCard {
  id: string;
  title: string;
  questions: { id: string; answers: unknown[] }[];
}

/** The long card seeded for this project's viewport size. */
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

async function openLongQuestion(page: Page, card: FreeCard) {
  await page.goto(KANBAN_URL);
  const opener = page.locator(`[data-board-card-id="${card.id}"]`);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  const question = detail.getByRole("listitem", { name: HEADLINE });
  return {
    detail,
    body: detail.getByTestId("kanban-card-body"),
    question,
    form: detail.getByTestId("kanban-answer-form"),
    box: detail.getByRole("textbox", { name: `Your reply to: ${HEADLINE}` }),
  };
}

/**
 * Where the question's last line sits on screen. Typing where the card leaves
 * the thread and its box too little room folds the header (DL-495 item 6),
 * which gives the thread more room and so changes its scroll offset: what must
 * not move is the line, not the offset.
 *
 * Read two frames on, after the fold a keystroke may set off has been laid
 * out and painted.
 */
function lineTop(question: Locator) {
  const line = question.getByText(LAST_LINE, { exact: false });
  return () =>
    line.evaluate(
      (el) =>
        new Promise<number>((done) =>
          requestAnimationFrame(() =>
            requestAnimationFrame(() => done(el.getBoundingClientRect().top)),
          ),
        ),
    );
}

/** What the reader sees at a point of the scroller: the question, or the box. */
async function seenAt(page: Page, body: Locator, fraction: number) {
  const scroller = await body.boundingBox();
  if (scroller === null) throw new Error("scroller not laid out");
  return page.evaluate(
    ({ x, y }) => {
      const hit = document.elementFromPoint(x, y);
      return {
        inForm: hit?.closest('[data-testid="kanban-answer-form"]') != null,
        inQuestion: hit?.closest("[data-question-id]") != null,
      };
    },
    {
      x: scroller.x + scroller.width / 2,
      y: scroller.y + scroller.height * fraction,
    },
  );
}

test.describe("long board question (live devserver)", () => {
  test("the reply box is pinned under the thread and stops at six lines", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const shot = (name: string) =>
      page.screenshot({ path: testInfo.outputPath(`${name}-${project}.png`) });
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    const { detail, body, question, form, box } = await openLongQuestion(
      page,
      card,
    );
    await expect(box).toBeFocused();

    await question.getByRole("button", { name: /^Show full question/ }).click();
    // The question is Markdown (DL-464): its numbered lines are a list, and
    // the tenth is its tenth item.
    const midLine = question
      .locator("[data-card-text] li")
      .filter({ hasText: "A line of context" })
      .nth(9);
    await expect(midLine).toBeAttached();

    // Long enough to scroll, which is the case under test.
    const { scrollHeight, clientHeight } = await body.evaluate((el) => ({
      scrollHeight: el.scrollHeight,
      clientHeight: el.clientHeight,
    }));
    expect(scrollHeight).toBeGreaterThan(clientHeight * 1.5);

    // Mid-question: nothing is pinned OVER the text. The form is pinned
    // under the thread's scroller, outside it, so the whole scroller shows
    // question, and the box shows too.
    await body.evaluate((el) => {
      el.scrollTop = (el.scrollHeight - el.clientHeight) / 3;
    });
    expect(
      await form.evaluate(
        (el) =>
          el.closest('[data-testid="kanban-card-body"]') === null &&
          !["sticky", "fixed", "absolute"].includes(
            getComputedStyle(el).position,
          ),
      ),
      "the form is outside the scroller, never laid over it",
    ).toBe(true);
    for (const at of [0.1, 0.5, 0.95]) {
      expect(await seenAt(page, body, at), `question at ${at}`).toEqual({
        inForm: false,
        inQuestion: true,
      });
    }
    const bodyBottom = (await body.boundingBox()) ?? { y: 0, height: 0 };
    const formTop = (await form.boundingBox())?.y ?? 0;
    expect(formTop, "the form sits under the thread").toBeGreaterThanOrEqual(
      bodyBottom.y + bodyBottom.height - 1,
    );
    // The box stays in view at the thread's top and at its end.
    for (const top of [0, Number.MAX_SAFE_INTEGER]) {
      await body.evaluate((el, at) => {
        el.scrollTop = at;
      }, top);
      await expect(box).toBeInViewport({ ratio: 1 });
    }

    // Typing while reading the END of the question: the text lands and the
    // question does not move. Real key presses, so the box re-measures its
    // text on each one as it does for a person typing.
    await body.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await box.focus();
    expect(
      await body.evaluate((el) => el.scrollTop),
      "scrolled to the end",
    ).toBeGreaterThan(0);
    await expect(question.getByText(LAST_LINE, { exact: false })).toBeVisible();
    const lastLineTop = lineTop(question);
    const before = await lastLineTop();
    await page.keyboard.type("B, with a note.");
    await expect(box).toHaveValue("B, with a note.");
    const after = await lastLineTop();
    expect(
      Math.abs(after - before),
      `the last line moved from y ${before} to ${after} with the header ${await detail.getAttribute("data-card-head")}`,
    ).toBeLessThanOrEqual(1);
    // In view as the thread clips it, not merely laid out.
    await expect(
      question.getByText(LAST_LINE, { exact: false }),
    ).toBeInViewport({ ratio: 1 });
    await expect(box).toBeInViewport({ ratio: 1 });
    await shot("long-question-typing");

    // Untouched, the box is one line and grows with its text, measured from
    // real layout. It stops at six lines and scrolls inside.
    const heightOf = async () => (await box.boundingBox())?.height ?? 0;
    const oneLine = await heightOf();
    expect(oneLine, "one line of text and its padding").toBeLessThanOrEqual(52);
    expect(oneLine).toBeGreaterThanOrEqual(40);
    await page.keyboard.type("\nA second line.");
    await expect.poll(heightOf).toBeGreaterThan(oneLine + 10);
    const lineStep = (await heightOf()) - oneLine;
    for (let i = 0; i < 20; i++) await page.keyboard.type("\nMore.");
    const sixLines = oneLine + (MAX_LINES - 1) * lineStep;
    await expect.poll(heightOf).toBeCloseTo(sixLines, 0);
    expect(
      await box.evaluate((el) => el.scrollHeight > el.clientHeight + 1),
      "past six lines the text scrolls inside the box",
    ).toBe(true);
    await shot("long-question-six-lines");
    // Text taken away gives the room back, down to one line.
    await page.keyboard.press("ControlOrMeta+A");
    await page.keyboard.type("Short again.");
    await expect.poll(heightOf).toBeCloseTo(oneLine, 0);
    // No grip: the box's size follows its text alone.
    await expect(form.getByRole("separator")).toHaveCount(0);

    // The box's text sits well inside its edges, and so does the thread's.
    const inset = await box.evaluate((el) => {
      const s = getComputedStyle(el);
      return Math.min(
        Number.parseFloat(s.paddingLeft),
        Number.parseFloat(s.paddingRight),
        Number.parseFloat(s.paddingTop),
      );
    });
    expect(inset, "the box's text clears its border").toBeGreaterThanOrEqual(
      12,
    );
    const questionInset = await question.evaluate((el) => {
      const s = getComputedStyle(el);
      return Math.min(
        Number.parseFloat(s.paddingLeft),
        Number.parseFloat(s.paddingTop),
      );
    });
    expect(questionInset).toBeGreaterThanOrEqual(12);

    // The card takes the board's own area (DL-460): the board's width is its
    // width up to a reading width, centred there (DL-578 item 5), with no
    // handle of its own.
    await expect(detail.getByRole("separator")).toHaveCount(0);
    const viewport = page.viewportSize();
    if (viewport === null) throw new Error("no viewport");
    const placed = await detail.boundingBox();
    if (placed === null) throw new Error("the card is not laid out");
    expect(placed.x).toBeGreaterThanOrEqual(0);
    expect(placed.x + placed.width).toBeLessThanOrEqual(viewport.width);
    expect(placed.width).toBeGreaterThan(Math.min(viewport.width - 64, 760));
    expect(placed.width).toBeLessThanOrEqual(768 + 1);
    expect(
      Math.abs(placed.x - (viewport.width - placed.x - placed.width)),
      "centred",
    ).toBeLessThanOrEqual(2);

    const bodyOverflows = await page.evaluate(() => {
      const el = document.scrollingElement ?? document.documentElement;
      return el.scrollWidth > el.clientWidth + 1;
    });
    expect(bodyOverflows, "no horizontal page scroll").toBe(false);
    expect(
      await body.evaluate((el) => el.scrollWidth > el.clientWidth + 1),
      "the card's body fits its width",
    ).toBe(false);
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);

    await page.keyboard.press("Escape");
    await expect(detail).toBeHidden();
  });

  // 280 is the desktop app's minimum window height (`tauri.conf.json`).
  for (const height of [280, 420]) {
    test(`a ${height}px-tall window still shows the question`, async ({
      page,
    }, testInfo) => {
      const errors = collectBrowserErrors(page);
      const card = await longCard(page, testInfo);
      await page.setViewportSize({ width: 1280, height });
      const { detail, body, question, box } = await openLongQuestion(
        page,
        card,
      );
      await expect(box).toBeFocused();

      // Clickable, not under the box.
      await question
        .getByRole("button", { name: /^Show full question/ })
        .click({ timeout: 5_000 });
      await expect(
        question
          .locator("[data-card-text] li")
          .filter({ hasText: "A line of context" })
          .nth(9),
      ).toBeAttached();

      // Mid-question, what the reader sees is the question, top to bottom.
      await body.evaluate((el) => {
        el.scrollTop = (el.scrollHeight - el.clientHeight) / 3;
      });
      for (const at of [0.1, 0.9]) {
        expect(
          await seenAt(page, body, at),
          `question text at ${at} of the scroller`,
        ).toEqual({ inForm: false, inQuestion: true });
      }
      await page.screenshot({
        path: testInfo.outputPath(
          `long-question-${height}px-${testInfo.project.name}.png`,
        ),
      });

      // Typing moves nothing the reader is looking at, though the window is
      // too short for the header, the thread and the box, so the header folds
      // to give the writing its room (DL-495 item 6).
      const settled = lineTop(question);
      const typingKeepsTheLine = async (at: "middle" | "end", text: string) => {
        await body.evaluate((el, where) => {
          el.scrollTop =
            where === "end"
              ? el.scrollHeight
              : (el.scrollHeight - el.clientHeight) / 2;
        }, at);
        await box.focus();
        // The pinned box is in sight, so focus scrolls nothing; WebKit settles
        // a frame after the focus all the same. Where it settles is what
        // typing must not move.
        let before = await settled();
        await expect
          .poll(async () => {
            const was = before;
            before = await settled();
            return Math.abs(before - was);
          })
          .toBeLessThanOrEqual(1);
        const typed = await box.inputValue();
        await page.keyboard.type(text);
        await expect(box).toHaveValue(typed + text);
        await expect(detail).toHaveAttribute("data-card-head", "hidden");
        const after = await settled();
        expect(
          Math.abs(after - before),
          `typing at the ${at}: the last line moved from y ${before} to ${after}`,
        ).toBeLessThanOrEqual(1);
      };
      // Mid-question, the header's room goes to the thread above the line.
      await typingKeepsTheLine("middle", "A.");
      // Focus back on the card: the writing is done. The header returns where
      // the card has room for it; a card shorter than `SHORT_PANEL_PX` (320)
      // keeps it folded to its one line, one press away (DL-578 item 5).
      await detail.focus();
      const short = await detail.evaluate((el) => el.clientHeight < 320);
      if (short) {
        await page.waitForTimeout(200);
        await expect(detail).toHaveAttribute("data-card-head", "hidden");
        await expect(
          detail.getByRole("button", { name: "Show header" }),
        ).toBeVisible();
      } else {
        await expect(detail).toHaveAttribute("data-card-head", "shown");
      }
      // At the end, where WebKit pulls the offset back as the scroller
      // changes size.
      await typingKeepsTheLine("end", " B.");

      expect(
        await page.evaluate(() => {
          const el = document.scrollingElement ?? document.documentElement;
          return el.scrollWidth > el.clientWidth + 1;
        }),
        "no horizontal page scroll",
      ).toBe(false);
      await expect(page.locator('[role="alert"]')).toHaveCount(0);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }
});
