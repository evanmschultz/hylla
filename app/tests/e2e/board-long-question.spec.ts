import {
  expect,
  type Locator,
  type Page,
  test,
  type TestInfo,
} from "@playwright/test";

import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

/**
 * A long board question read and answered at once, against the LIVE devserver
 * (HYLLA.md §9): the question scrolls under an answer box pinned in view, the
 * box and the panel resize by keyboard and by drag, typing never moves what
 * the reader is looking at, and a short window still shows the question.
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
/** The panel keeps at least this much of the question on screen above the box. */
const QUESTION_MIN_PX = 96;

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
    form: question.getByTestId("kanban-answer-form"),
    box: question.getByRole("textbox", { name: `Your answer to: ${HEADLINE}` }),
  };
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

/** Px of the scroller, from its top, that the answer form does not cover. */
async function uncoveredPx(body: Locator, form: Locator): Promise<number> {
  const scroller = await body.boundingBox();
  const box = await form.boundingBox();
  if (scroller === null || box === null) throw new Error("not laid out");
  const off =
    box.y >= scroller.y + scroller.height || box.y + box.height <= scroller.y;
  return off ? scroller.height : Math.max(0, box.y - scroller.y);
}

test.describe("long board question (live devserver)", () => {
  test("the answer box stays in view while the question scrolls, and resizes", async ({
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

    await question.getByText("Show full question").click();
    const midLine = question.getByText("10. A line of context", {
      exact: false,
    });
    await expect(midLine).toBeAttached();

    // Long enough to scroll, which is the case under test.
    const { scrollHeight, clientHeight } = await body.evaluate((el) => ({
      scrollHeight: el.scrollHeight,
      clientHeight: el.clientHeight,
    }));
    expect(scrollHeight).toBeGreaterThan(clientHeight * 1.5);

    // Mid-question: the box is pinned to the bottom of the scroller, whole.
    await body.evaluate((el) => {
      el.scrollTop = (el.scrollHeight - el.clientHeight) / 3;
    });
    const scroller = await body.boundingBox();
    const pinned = await form.boundingBox();
    if (scroller === null || pinned === null) throw new Error("not laid out");
    expect(
      Math.abs(pinned.y + pinned.height - (scroller.y + scroller.height)),
      "the form sits on the scroller's bottom edge",
    ).toBeLessThanOrEqual(2);
    await expect(box).toBeInViewport({ ratio: 1 });
    // The question is readable above it, not covered.
    expect(await seenAt(page, body, 1 / 3)).toEqual({
      inForm: false,
      inQuestion: true,
    });

    // Typing while reading the END of the question: the text lands and the
    // question does not move. Real key presses, so the box re-measures its
    // text on each one as it does for a person typing.
    await body.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await box.focus();
    const before = await body.evaluate((el) => el.scrollTop);
    expect(before, "scrolled to the end").toBeGreaterThan(0);
    await expect(question.getByText(LAST_LINE, { exact: false })).toBeVisible();
    await page.keyboard.type("B, with a note.");
    await expect(box).toHaveValue("B, with a note.");
    const after = await body.evaluate((el) => el.scrollTop);
    expect(
      Math.abs(after - before),
      `scrollTop ${before} → ${after} after typing`,
    ).toBeLessThanOrEqual(1);
    await shot("long-question-sticky");

    // Untouched, the box is one line and grows with its text, measured from
    // real layout: six lines are at least 120px of text at the smallest line
    // height here. It stops at its share of the screen and scrolls inside.
    const heightOf = async () => (await box.boundingBox())?.height ?? 0;
    const oneLine = await heightOf();
    expect(oneLine, "one line of text and its padding").toBeLessThanOrEqual(52);
    expect(oneLine).toBeGreaterThanOrEqual(40);
    for (let i = 0; i < 5; i++) await page.keyboard.type("\nAnother line.");
    await expect.poll(heightOf).toBeGreaterThan(120);
    const share = (page.viewportSize()?.height ?? 0) * 0.4;
    for (let i = 0; i < 20; i++) await page.keyboard.type("\nMore.");
    await expect.poll(heightOf).toBeGreaterThan(oneLine * 3);
    expect(await heightOf()).toBeLessThanOrEqual(share + 1);
    expect(
      await box.evaluate((el) => el.scrollHeight > el.clientHeight + 1),
      "past its share of the screen the text scrolls inside the box",
    ).toBe(true);
    // Text taken away gives the room back, down to one line.
    await page.keyboard.press("ControlOrMeta+A");
    await page.keyboard.type("Short again.");
    await expect.poll(heightOf).toBeCloseTo(oneLine, 0);
    for (let i = 0; i < 5; i++) await page.keyboard.type("\nAnother line.");
    await expect.poll(heightOf).toBeGreaterThan(120);

    // The resize handle is reached by keyboard, and shows it has focus.
    const handle = form.getByRole("separator", { name: "Resize answer box" });
    await box.focus();
    await page.keyboard.press("Shift+Tab");
    await expect(handle).toBeFocused();
    expect(await handle.evaluate((el) => el.matches(":focus-visible"))).toBe(
      true,
    );
    const ring = await handle.evaluate((el) => getComputedStyle(el).boxShadow);
    expect(ring, "a visible focus ring").not.toBe("none");
    await shot("long-question-handle-focus");

    const start = await heightOf();
    await page.keyboard.press("Shift+ArrowUp");
    await page.keyboard.press("Shift+ArrowUp");
    await expect.poll(heightOf).toBeCloseTo(start + 128, 0);
    await expect(handle).toHaveAttribute(
      "aria-valuenow",
      String(Math.round(start + 128)),
    );

    // And by pointer: dragging the top edge up makes the box taller.
    const grip = await handle.boundingBox();
    if (grip === null) throw new Error("handle not laid out");
    const keyed = await heightOf();
    await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2);
    await page.mouse.down();
    await page.mouse.move(
      grip.x + grip.width / 2,
      grip.y + grip.height / 2 - 40,
      { steps: 4 },
    );
    await page.mouse.up();
    await expect.poll(heightOf).toBeCloseTo(keyed + 40, -1);
    await shot("long-question-resized-box");

    // At its largest, the box still leaves the question readable above it.
    await handle.focus();
    await page.keyboard.press("End");
    await body.evaluate((el) => {
      el.scrollTop = (el.scrollHeight - el.clientHeight) / 3;
    });
    expect(await uncoveredPx(body, form)).toBeGreaterThanOrEqual(
      QUESTION_MIN_PX - 1,
    );
    await shot("long-question-largest-box");
    // And back down to its minimum, whatever it holds.
    await page.keyboard.press("Home");
    await expect(handle).toHaveAttribute("aria-valuenow", "48");
    await expect.poll(heightOf).toBeCloseTo(48, 0);

    // The panel's width: a desktop choice, from `sm` up.
    const widthHandle = detail.getByRole("separator", { name: "Resize panel" });
    const viewport = page.viewportSize();
    if (viewport === null) throw new Error("no viewport");
    const widthOf = async () => (await detail.boundingBox())?.width ?? 0;
    if (viewport.width < 640) {
      await expect(widthHandle).toBeHidden();
      expect(await widthOf()).toBeCloseTo(viewport.width, 0);
    } else {
      await expect(widthHandle).toBeVisible();
      const narrow = await widthOf();
      await widthHandle.focus();
      await page.keyboard.press("Shift+ArrowLeft");
      await expect.poll(widthOf).toBeCloseTo(narrow + 64, 0);
      await page.keyboard.press("End");
      // Wide as the window allows, less a strip of the board.
      await expect.poll(widthOf).toBeCloseTo(viewport.width - 48, 0);
      await shot("long-question-wide-panel");
    }

    const bodyOverflows = await page.evaluate(() => {
      const el = document.scrollingElement ?? document.documentElement;
      return el.scrollWidth > el.clientWidth + 1;
    });
    expect(bodyOverflows, "no horizontal page scroll").toBe(false);
    expect(
      await body.evaluate((el) => el.scrollWidth > el.clientWidth + 1),
      "the panel body fits its width",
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
      const { body, question, form, box } = await openLongQuestion(page, card);
      await expect(box).toBeFocused();

      // Clickable, not under the box.
      await question.getByText("Show full question").click({ timeout: 5_000 });
      await expect(
        question.getByText("10. A line of context", { exact: false }),
      ).toBeAttached();

      // Even with the box at its largest, mid-question the reader sees at
      // least a few lines of question, and what they see is the question.
      const handle = form.getByRole("separator", { name: "Resize answer box" });
      await handle.focus();
      await page.keyboard.press("End");
      await body.evaluate((el) => {
        el.scrollTop = (el.scrollHeight - el.clientHeight) / 3;
      });
      const shown = await uncoveredPx(body, form);
      expect(shown, "question px not under the box").toBeGreaterThanOrEqual(
        QUESTION_MIN_PX - 1,
      );
      const scroller = await body.boundingBox();
      if (scroller === null) throw new Error("scroller not laid out");
      expect(
        await seenAt(page, body, shown / 2 / scroller.height),
        "what shows above the box is question text",
      ).toEqual({ inForm: false, inQuestion: true });
      await page.screenshot({
        path: testInfo.outputPath(
          `long-question-${height}px-${testInfo.project.name}.png`,
        ),
      });

      // Typing at the end of the question moves nothing here either.
      await body.evaluate((el) => {
        el.scrollTop = el.scrollHeight;
      });
      await box.focus();
      // The card ends with its Delete section, so at the very end the box is
      // out of sight and the engine brings it back, WebKit a frame after the
      // focus. The place it settles is what typing must not move.
      const settled = () =>
        body.evaluate(
          (el) =>
            new Promise<number>((done) =>
              requestAnimationFrame(() =>
                requestAnimationFrame(() => done(el.scrollTop)),
              ),
            ),
        );
      let before = await settled();
      await expect
        .poll(async () => {
          const was = before;
          before = await settled();
          return Math.abs(before - was);
        })
        .toBeLessThanOrEqual(1);
      await page.keyboard.type("A.");
      await expect(box).toHaveValue("A.");
      const head = await page
        .getByTestId("kanban-card-detail")
        .getAttribute("data-card-head");
      expect(
        Math.abs((await body.evaluate((el) => el.scrollTop)) - before),
        `scrolled from ${before} with the header ${head}`,
      ).toBeLessThanOrEqual(1);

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
