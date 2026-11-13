import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import {
  expect,
  type Locator,
  type Page,
  type TestInfo,
  test,
} from "./protocol-capture";
import { workWrite } from "./work-writes";

/**
 * A long board question read and replied to, against the LIVE devserver:
 * the reply box is pinned under the thread, never over it, so
 * it stays in view however far the question scrolls (DL-546 item 2); it
 * starts at one line and stops at six, typing never moves what the reader is
 * looking at, and a short window still shows the question.
 *
 * Runs in Chromium and in WebKit, the engine the desktop app renders with:
 * WebKit pulls a scroll position back the moment its scroller shortens, where
 * Chromium may not.
 *
 * Each test makes its OWN long question with the product's CLI, sized from
 * the window it runs in: a fixed seed long enough for one window is too short
 * for a taller one, or for a card given more of the window, and then nothing
 * scrolls and the case under test is gone.
 */

const KANBAN_URL = "/kanban.html";
const HEADLINE = "Which way should long board questions be shown?";
/** The last line of the question. */
const LAST_LINE = "B: the answer box stays in reach";
/** The most lines the reply box grows to (`COMPOSER_MAX_LINES`). */
const MAX_LINES = 6;
const ORCH = "e2e-orchestrator";

interface FreeCard {
  id: string;
}

/** The question's text under its title: `contextLines` numbered lines, then its parts. */
function longQuestion(contextLines: number): string {
  const context = Array.from(
    { length: contextLines },
    (_, i) =>
      `${i + 1}. A line of context the developer needs before choosing, long enough to wrap on a phone screen.`,
  );
  const option = (letter: string, says: string) => [
    `${letter}. ${says}`,
    ...Array.from(
      { length: 6 },
      (_, i) =>
        `   Detail ${i + 1} of option ${letter}, written out so the question runs long.`,
    ),
  ];
  return [
    "WHAT HAPPENED",
    ...context,
    "",
    "QUESTION",
    "Should the sections fold, or should the whole question scroll under a pinned answer box?",
    "",
    "OPTIONS",
    ...option("A", "Fold each section; open one at a time."),
    ...option("B", "Scroll the whole question; pin the answer box below it."),
    ...option("C", "Show the question in its own window."),
    "",
    "RECOMMENDATION",
    `${LAST_LINE} while every line stays readable.`,
  ].join("\n");
}

/**
 * A card holding one long question, made for this test. Long enough that its
 * numbered lines alone are twice the window's height at the smallest line the
 * app declares, so the thread scrolls in any part of the window the card gets.
 */
async function longCard(page: Page, testInfo: TestInfo): Promise<FreeCard> {
  await page.goto(KANBAN_URL);
  const room = await page.evaluate(() => {
    const declared = getComputedStyle(document.documentElement)
      .getPropertyValue("--text-small--line-height")
      .trim();
    const probe = document.createElement("div");
    probe.style.lineHeight = "var(--text-small--line-height)";
    probe.textContent = "x";
    document.body.append(probe);
    const line = probe.getBoundingClientRect().height;
    probe.remove();
    return { declared, line, window: window.innerHeight };
  });
  expect(room.declared, "the app declares its smallest line").not.toBe("");
  expect(room.line).toBeGreaterThan(0);
  const lines = Math.ceil((2 * room.window) / room.line);
  const raw = `${testInfo.project.name}-${testInfo.testId}-${testInfo.retry}-${Date.now().toString(36)}`;
  let h = 0;
  for (const c of raw) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  const key = `e2e-longq-${h.toString(36)}${Date.now().toString(36).slice(-4)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `Long question ${testInfo.project.name}`,
    body: "Made by board-long-question.spec.ts.",
  }) as { node_id: string };
  workWrite("hylla_question_ask", {
    card_id: key,
    author: ORCH,
    title: HEADLINE,
    body: longQuestion(lines),
  });
  return { id: card.node_id };
}

async function openLongQuestion(page: Page, card: FreeCard) {
  // longCard already opened this page to measure its actual line height.
  // A second navigation cancels that page's pending lazy module imports.
  const opener = await boardTile(page, card.id);
  await expect(opener).toBeAttached({ timeout: 30_000 });
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  const question = detail.getByRole("listitem", { name: HEADLINE });
  // A card opens with its box folded (DL-605 item 3): the person opens it.
  await openPinnedBox(detail);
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
    await expect(box).toBeVisible();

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

    // The card takes the board's whole area (DL-460, DL-605 item 1), edge to
    // edge, with no handle of its own.
    await expect(detail.getByRole("separator")).toHaveCount(0);
    const viewport = page.viewportSize();
    if (viewport === null) throw new Error("no viewport");
    const placed = await detail.boundingBox();
    if (placed === null) throw new Error("the card is not laid out");
    expect(placed.x).toBeLessThanOrEqual(1);
    expect(placed.width).toBeGreaterThanOrEqual(viewport.width - 1);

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
      await expect(box).toBeVisible();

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
      // too short for much more than the one bar, the thread and the box
      // (DL-495 item 6); the header stays folded as the card opened.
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
      await typingKeepsTheLine("middle", "A.");
      // Focus back on the card: the writing is done, and the header stays as
      // the person left it, one press on the title away.
      await detail.focus();
      await page.waitForTimeout(200);
      await expect(detail).toHaveAttribute("data-card-head", "hidden");
      await expect(detail.getByTestId("kanban-card-head-toggle")).toBeVisible();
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
