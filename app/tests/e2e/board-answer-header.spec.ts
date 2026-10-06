import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { workWrite } from "./work-writes";

/**
 * Answering a board question against the LIVE devserver (HYLLA.md §9): the
 * card's header gives its room to the question while an answer is typed,
 * Delete sits away from Back and asks first, and a column shows its declared
 * words, never its id.
 *
 * The keyboard is a stand-in (`fake-keyboard.ts` says what it cannot show).
 *
 * SEED CONTRACT — reads the long card `fixtures/e2e-seed-board.json` writes
 * for this project's size. It never sends and never confirms a delete.
 */

const KANBAN_URL = "/kanban.html";
const HEADLINE = "Which way should long board questions be shown?";

interface FreeCard {
  id: string;
  title: string;
  column: string;
  questions: { answers: unknown[] }[];
}

async function board(page: Page): Promise<{
  columns: { name: string; label: string | null }[];
  free_cards: FreeCard[];
}> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  return res.json();
}

async function longCard(page: Page, testInfo: TestInfo): Promise<FreeCard> {
  const viewport = testInfo.project.use.viewport;
  if (viewport == null) throw new Error("the project declares no viewport");
  const size = `${viewport.width}x${viewport.height}`;
  const card = (await board(page)).free_cards.find(
    (c) => c.id.includes("/e2e-long-") && c.id.endsWith(`-${size}`),
  );
  if (card === undefined)
    throw new Error(
      `no long card seeded for ${size}; the devserver runs without --seed-board`,
    );
  expect(card.questions[0].answers, "the spec never answers it").toEqual([]);
  return card;
}

async function open(page: Page, card: FreeCard, phone: boolean) {
  if (phone) await page.addInitScript(fakeKeyboard);
  await page.goto(KANBAN_URL);
  const opener = page.locator(`[data-board-card-id="${card.id}"]`);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  if (phone) await mountPhoneHandling(page);
  const detail = page.getByTestId("kanban-card-detail");
  const question = detail.getByRole("listitem", { name: HEADLINE });
  const box = question.getByRole("textbox", {
    name: `Your answer to: ${HEADLINE}`,
  });
  await expect(box).toBeFocused();
  return { detail, question, box };
}

/** Where the header, the question and the answer box sit on screen. */
async function layout(page: Page) {
  return page.evaluate(() => {
    const panel = document.querySelector<HTMLElement>(
      '[data-testid="kanban-card-detail"]',
    );
    const header = panel?.querySelector('[data-slot="card-header"]');
    const body = panel?.querySelector('[data-testid="kanban-card-body"]');
    const form = panel?.querySelector('[data-testid="kanban-answer-form"]');
    const headline = form?.closest("li")?.querySelector("h4");
    const back = panel?.querySelector('[data-testid="kanban-card-back"]');
    if (!panel || !header || !body || !form || !headline || !back)
      throw new Error("the card panel is not laid out");
    const vv = window.visualViewport;
    const keyboardTop = vv ? vv.offsetTop + vv.height : window.innerHeight;
    const h = headline.getBoundingClientRect();
    const f = form.getBoundingClientRect();
    const b = body.getBoundingClientRect();
    // Send, not the form's end: this desktop page wraps a shortcut line under
    // Send, which the phone build, with no keys to name, never renders.
    const send = form.querySelector('[type="submit"]')?.getBoundingClientRect();
    const hit = document.elementFromPoint(
      h.left + Math.min(h.width, 40) / 2,
      h.top + h.height / 2,
    );
    return {
      head: panel.dataset.cardHead ?? null,
      headerPx: header.getBoundingClientRect().height,
      bodyTop: b.top,
      bodyBottom: b.bottom,
      scrollTop: body.scrollTop,
      scrollable: body.scrollHeight - body.clientHeight,
      formTop: f.top,
      formBottom: f.bottom,
      sendBottom: send?.bottom ?? f.bottom,
      formPinned: getComputedStyle(form).position === "sticky",
      headlineTop: h.top,
      headlineBottom: h.bottom,
      headlineOnTop: hit === headline || headline.contains(hit),
      keyboardTop,
      // Back leaves with the header, clipped to nothing, and is still there.
      backShown: (() => {
        const h = header.getBoundingClientRect();
        const k = back.getBoundingClientRect();
        return (
          h.height > 1 && k.top >= h.top - 0.5 && k.bottom <= h.bottom + 0.5
        );
      })(),
    };
  });
}

/**
 * The question's first line wholly on screen, above the box and the keyboard.
 * The box sits under the question in the flow, so scrolled up to the top of a
 * long question it is out of sight below, which is where it belongs.
 */
function questionReadable(at: Awaited<ReturnType<typeof layout>>): string {
  const where = JSON.stringify(at);
  const shownBottom = Math.min(at.bodyBottom, at.keyboardTop);
  const formShown = at.formTop < shownBottom;
  if (formShown && at.sendBottom > at.keyboardTop + 0.5)
    return `the answer box runs under the keyboard: ${where}`;
  if (at.headlineTop < at.bodyTop - 0.5)
    return `the question is cut off above: ${where}`;
  if (at.headlineBottom > at.formTop + 0.5)
    return `the question is under the answer box: ${where}`;
  if (!at.headlineOnTop) return `something covers the question: ${where}`;
  // Room to read on: about four lines between the header and the box.
  if ((formShown ? at.formTop : shownBottom) - at.bodyTop < 96)
    return `under four lines of question show: ${where}`;
  return "readable";
}

/** A wheel turn over the question, as a finger drag is on the phone. */
async function wheel(page: Page, dy: number): Promise<void> {
  const body = page.getByTestId("kanban-card-body");
  const at = await body.boundingBox();
  if (at === null) throw new Error("no card body");
  await page.mouse.move(at.x + at.width / 2, at.y + 40);
  await page.mouse.wheel(0, dy);
}

const PHONES = [
  // An iPhone 14/15/16: keys, suggestions and the form bar are about 336 pt.
  { name: "390x844", width: 390, height: 844, keyboard: 336 },
  // An iPhone SE: about 304 pt.
  { name: "375x667", width: 375, height: 667, keyboard: 304 },
];

test.describe("answering a board question (live devserver)", () => {
  for (const phone of PHONES) {
    test(`phone ${phone.name}: the header gives way to the question while an answer is typed`, async ({
      page,
    }, testInfo) => {
      test.skip(
        !testInfo.project.name.endsWith("375x667"),
        "sets its own phone size; one project per engine runs it",
      );
      const errors = collectBrowserErrors(page);
      const card = await longCard(page, testInfo);
      await page.setViewportSize({ width: phone.width, height: phone.height });
      const { detail, question, box } = await open(page, card, true);
      const shot = (step: string) =>
        page.screenshot({
          path: testInfo.outputPath(
            `answer-${phone.name}-${step}-${testInfo.project.name}.png`,
          ),
        });
      const title = detail.locator('[data-slot="card-title"]');

      // Opened, no keyboard yet: the header is whole.
      await shot("1-opened");
      expect((await layout(page)).headerPx).toBeGreaterThan(40);

      // The keyboard comes up under the focused box.
      await showKeyboard(page, phone.keyboard);
      await page.keyboard.type("B, with a note.");
      await shot("2-typing");
      await expect.poll(async () => (await layout(page)).head).toBe("hidden");
      await expect
        .poll(async () => questionReadable(await layout(page)))
        .toBe("readable");
      const typing = await layout(page);
      // Folded to its one line: the title and the arrow that brings it back.
      expect(typing.headerPx, "the header takes one line").toBeLessThanOrEqual(
        52,
      );
      expect(typing.formPinned, "the box is in the flow").toBe(false);
      expect(typing.backShown).toBe(false);
      // One header, never the header and a copy of it (DL-495 item 6).
      await expect(detail.getByTestId("kanban-card-head-bar")).toHaveCount(0);
      await expect(detail.getByText(card.title, { exact: true })).toHaveCount(
        1,
      );
      await expect(title).toBeVisible();
      await expect(detail).toHaveAccessibleName(card.title);

      // A long question is read by scrolling it; nothing is pinned over it,
      // and the header stays away. The box sits under the question, near the
      // card's end, so the question is read by scrolling back up from it.
      await question.getByText("Show full question").click();
      await box.focus();
      await expect
        .poll(async () => (await layout(page)).scrollable)
        .toBeGreaterThan(1000);
      // WebKit brings a focused box into view a frame after the focus.
      await expect
        .poll(async () => (await layout(page)).scrollTop)
        .toBeGreaterThan(600);
      await wheel(page, -800);
      await expect
        .poll(async () => {
          const at = await layout(page);
          return at.scrollable - at.scrollTop;
        })
        .toBeGreaterThan(400);
      const mid = await layout(page);
      expect(mid.head).toBe("hidden");
      expect(mid.formPinned).toBe(false);
      expect(
        mid.scrollable - mid.scrollTop,
        "not at the end of the card",
      ).toBeGreaterThan(100);
      // Last in each step: a screenshot resizes the window, which the phone
      // handling answers as a turn by bringing the box back into view.
      await shot("3-long-scrolled");

      // Typed into, the box grows a line at a time and stays above the
      // keyboard while it does.
      const boxHeight = async () => (await box.boundingBox())?.height ?? 0;
      const oneLine = await boxHeight();
      for (const line of ["\nSecond line.", "\nThird line."]) {
        await page.keyboard.type(line);
      }
      await expect.poll(boxHeight).toBeGreaterThan(oneLine + 30);
      const grownBox = await box.boundingBox();
      const boxBottom = (grownBox?.y ?? 0) + (grownBox?.height ?? 0);
      const grown = await layout(page);
      expect(boxBottom).toBeLessThanOrEqual(grown.keyboardTop + 0.5);
      await shot("3b-box-grown");
      const axeGrown = await new AxeBuilder({ page })
        .include('[data-testid="kanban-card-detail"]')
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(
        axeGrown.violations,
        JSON.stringify(axeGrown.violations, null, 2),
      ).toEqual([]);

      // Scrolling back up to re-read keeps the header away: the room is the
      // question's while an answer is typed above the keyboard.
      // Typing brought the line being typed back into sight, so the reading
      // starts from where the box is now.
      const atBox = (await layout(page)).scrollTop;
      await wheel(page, -60);
      await expect
        .poll(async () => (await layout(page)).scrollTop)
        .toBeLessThan(atBox - 30);
      await wheel(page, -(atBox + 400));
      await expect.poll(async () => (await layout(page)).scrollTop).toBe(0);
      // And a pull down at the top.
      await wheel(page, -120);
      expect((await layout(page)).head).toBe("hidden");
      expect(
        questionReadable(await layout(page)),
        "the question's first lines, not a header, fill the room",
      ).toBe("readable");
      await shot("4-scrolled-up");

      // The folded header's arrow brings it back, and keeps it open; the
      // keyboard stays up through both.
      const arrow = detail.getByTestId("kanban-card-head-toggle");
      await expect(arrow).toBeVisible();
      await expect(arrow).toHaveAccessibleName("Show header");
      for (const side of ["height", "width"] as const) {
        expect(
          (await arrow.boundingBox())?.[side] ?? 0,
          "a 44pt target",
        ).toBeGreaterThanOrEqual(44);
      }
      await arrow.click();
      await expect.poll(async () => (await layout(page)).head).toBe("shown");
      await expect(box).toBeFocused();
      await shot("4b-header-back");
      const back = await layout(page);
      expect(back.headerPx).toBeGreaterThan(52);
      expect(back.backShown).toBe(true);
      await expect(title).toBeVisible();
      await expect(arrow).toHaveAccessibleName("Hide header");

      // Card actions stays while an answer is typed, a finger's size, and
      // still named in words. A card left tight by the keyboard keeps it on
      // Back's row: `phone-keyboard-typing.spec.ts` sizes the board as the
      // phone app does, which this page's whole height never is.
      const actions = detail.getByRole("button", { name: "Card actions" });
      await expect(actions).toBeVisible();
      await expect(actions).toBeInViewport({ ratio: 1 });
      const actionsBox = await actions.boundingBox();
      expect(actionsBox?.width ?? 0).toBeGreaterThanOrEqual(44);
      expect(actionsBox?.height ?? 0).toBeGreaterThanOrEqual(44);
      await shot("4c-card-actions-typing");

      // Kept open: the next key typed leaves it, and is typed.
      await page.keyboard.type(" More.");
      await expect(box).toHaveValue(
        "B, with a note.\nSecond line.\nThird line. More.",
      );
      await page.waitForTimeout(200);
      expect((await layout(page)).head).toBe("shown");

      // The arrow folds it again at once, and the keyboard stays.
      await arrow.click();
      await expect.poll(async () => (await layout(page)).head).toBe("hidden");
      await expect(box).toBeFocused();
      await page.keyboard.type(" And more.");

      // By keyboard: focus reaching Back brings the header back with it.
      const toBoard = detail.getByRole("button", { name: "Back to board" });
      await toBoard.focus();
      await expect.poll(async () => (await layout(page)).head).toBe("shown");
      await expect(toBoard).toBeVisible();
      expect((await layout(page)).backShown).toBe(true);

      // The keyboard put away: the header is back, whole.
      await box.focus();
      await expect.poll(async () => (await layout(page)).head).toBe("hidden");
      await box.blur();
      await showKeyboard(page, 0);
      await expect.poll(async () => (await layout(page)).head).toBe("shown");
      await shot("5-keyboard-away");

      await expect(box).toHaveValue(
        "B, with a note.\nSecond line.\nThird line. More. And more.",
      );
      await expect(page.locator('[role="alert"]')).toHaveCount(0);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }

  /**
   * Someone else answers the question while an answer is being typed above
   * the keyboard. The answer is put above the box and pushes it down: without
   * care the box, the lines saying what became of the text and the buttons
   * under them all end up below the keyboard.
   *
   * A zoomed phone: an iPhone 17 Pro at 150% lays its page out 268 px wide.
   * The card is this case's own, so the long card is never answered.
   */
  test("a question closed by someone else while an answer is typed keeps the box and what it says above the keyboard", async ({
    page,
  }, testInfo) => {
    test.skip(
      !testInfo.project.name.endsWith("375x667"),
      "sets its own phone size; one project per engine runs it",
    );
    test.setTimeout(90_000);
    const errors = collectBrowserErrors(page);
    const ASKED = "Which padding?";
    const TYPED = "Four pixels on every side.";
    const key = `e2e-closed-typing-${testInfo.project.name}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "backlog",
      title: "Closed while typing",
      body: "Minted by board-answer-header.spec.ts.",
    }) as { node_id: string };
    const asked = workWrite("hylla_question_ask", {
      card_id: key,
      author: "e2e-orchestrator",
      title: ASKED,
      body: "Say how the strip should be padded.",
    }) as { node_id: string };

    const ZOOM = 1.5;
    await page.setViewportSize({
      width: Math.round(402 / ZOOM),
      height: Math.round(874 / ZOOM),
    });
    await page.addInitScript(fakeKeyboard);
    await page.goto(KANBAN_URL);
    await page.evaluate((z) => {
      document.documentElement.style.setProperty("--app-zoom", String(z));
    }, ZOOM);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    await mountPhoneHandling(page);
    const detail = page.getByTestId("kanban-card-detail");
    const box = detail.getByRole("textbox", {
      name: `Your answer to: ${ASKED}`,
    });
    await expect(box).toBeFocused();
    await showKeyboard(page, Math.round(336 / ZOOM));
    await page.keyboard.type(TYPED);

    /**
     * How far the box's top and the form's last button lie outside what shows.
     * The last button, not the form: on this desktop page a shortcut line
     * wraps under Send, and the phone build, which has no keys to name, never
     * renders it.
     */
    const outside = () =>
      page.evaluate(() => {
        const panel = document.querySelector(
          '[data-testid="kanban-card-detail"]',
        );
        const body = panel?.querySelector('[data-testid="kanban-card-body"]');
        const form = panel?.querySelector('[data-testid="kanban-answer-form"]');
        const field = form?.querySelector("textarea");
        const buttons = form?.querySelectorAll("button");
        const last = buttons?.[buttons.length - 1];
        if (!body || !form || !field || !last)
          throw new Error("no answer form");
        const vv = window.visualViewport;
        const keyboardTop = vv ? vv.offsetTop + vv.height : window.innerHeight;
        const shown = body.getBoundingClientRect();
        return {
          above: Math.max(0, shown.top - field.getBoundingClientRect().top),
          below: Math.max(
            0,
            last.getBoundingClientRect().bottom -
              Math.min(shown.bottom, keyboardTop),
          ),
        };
      });
    expect(await outside(), "typing: the box is in view").toEqual({
      above: 0,
      below: 0,
    });

    workWrite("hylla_question_answer", {
      question_id: asked.node_id,
      author: "e2e-orchestrator",
      body: "Withdrawn. The strip's padding was decided on another card, and this question is closed.",
    });

    const closed = detail.getByTestId("kanban-answer-closed");
    await expect(closed).toBeAttached({ timeout: 15_000 });
    await expect
      .poll(async () => {
        const at = await outside();
        return Math.max(at.above, at.below);
      })
      .toBeLessThanOrEqual(0.5);
    // On screen as a person sees it, not only inside the scroller's box.
    await expect(closed).toBeInViewport({ ratio: 1 });
    await expect(box).toBeInViewport({ ratio: 1 });
    await expect(
      detail.getByRole("button", { name: "Copy my text" }),
    ).toBeInViewport({ ratio: 1 });
    await expect(box).toHaveValue(TYPED);
    await expect(box).toBeFocused();
    await page.screenshot({
      path: testInfo.outputPath(
        `closed-while-typing-${testInfo.project.name}.png`,
      ),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("an unsent answer is kept through closing the card and reloading the page, until it is deleted", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    const { detail, box } = await open(page, card, false);
    const typed = "Half an answer,\nwritten before the link dropped.";
    const oneLine = (await box.boundingBox())?.height ?? 0;
    expect(oneLine, "the box starts as one line").toBeLessThanOrEqual(52);
    await page.keyboard.type(typed);
    await expect(box).toHaveValue(typed);

    // Closed and opened again: the text is where it was left.
    await page.keyboard.press("Escape");
    await expect(detail).toBeHidden();
    await page.locator(`[data-board-card-id="${card.id}"]`).click();
    await expect(box).toHaveValue(typed);
    await expect(box).toBeFocused();
    // Carried on from where it stopped, and shown whole.
    expect(
      await box.evaluate((el: HTMLTextAreaElement) => el.selectionStart),
    ).toBe(typed.length);
    expect((await box.boundingBox())?.height ?? 0).toBeGreaterThan(oneLine);

    // The page gone and back, as the app is after a relaunch.
    await page.reload();
    await page.locator(`[data-board-card-id="${card.id}"]`).click();
    await expect(box).toHaveValue(typed);
    await page.screenshot({
      path: testInfo.outputPath(`draft-kept-${testInfo.project.name}.png`),
    });

    // Deleting it is the developer's own to do, and it stays deleted.
    await page.keyboard.press("ControlOrMeta+A");
    await page.keyboard.press("Backspace");
    await expect(box).toHaveValue("");
    await page.reload();
    await page.locator(`[data-board-card-id="${card.id}"]`).click();
    await expect(box).toHaveValue("");
    await expect
      .poll(async () => (await box.boundingBox())?.height ?? 0)
      .toBeCloseTo(oneLine, 0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("the first scroll down a long question folds the header at once, and its arrow returns it, without moving the text", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    const { detail, question } = await open(page, card, false);
    await question.getByText("Show full question").click();
    const shot = (step: string) =>
      page.screenshot({
        path: testInfo.outputPath(
          `header-scroll-${step}-${testInfo.project.name}.png`,
        ),
      });
    await expect
      .poll(async () => (await layout(page)).scrollable)
      .toBeGreaterThan(300);
    // With no keyboard, a focused box alone leaves the header where it is.
    expect((await layout(page)).head).toBe("shown");
    await shot("1-top");

    /** A line of the question, to see whether the flip moves the text. */
    const markTop = () =>
      detail
        .getByTestId("kanban-card-body")
        .locator("details[open] > div")
        .first()
        .evaluate((el) => el.getBoundingClientRect().top);

    // A scroll far shorter than the header: no waiting for the header's
    // height to go by first.
    const before = await markTop();
    await wheel(page, 40);
    await expect.poll(async () => (await layout(page)).head).toBe("hidden");
    await shot("2-down");
    // The text moved by what was scrolled, not by the header's height too.
    await expect
      .poll(async () => Math.abs(before - (await markTop()) - 40))
      .toBeLessThanOrEqual(2);

    // Reading on and back up leaves it folded.
    await wheel(page, 300);
    await expect
      .poll(async () => Math.abs(before - (await markTop()) - 340))
      .toBeLessThanOrEqual(2);
    await wheel(page, -80);
    await expect
      .poll(async () => Math.abs(before - (await markTop()) - 260))
      .toBeLessThanOrEqual(2);
    expect((await layout(page)).head).toBe("hidden");
    await shot("3-up");

    // The arrow returns it, and the line being read stays where it is.
    const down = await markTop();
    await detail.getByRole("button", { name: "Show header" }).click();
    await expect.poll(async () => (await layout(page)).head).toBe("shown");
    await shot("4-arrow");
    expect(Math.abs((await markTop()) - down)).toBeLessThanOrEqual(2);
    expect((await layout(page)).backShown).toBe(true);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("Delete lives in the one card actions control, never beside Back, and one tap deletes nothing", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    const { detail } = await open(page, card, false);

    // The header holds Back, its own arrow, and the one control that
    // changes the card's state (DL-434 item 2); no lone Delete or Archive.
    const headerKeys = detail
      .locator('[data-slot="card-header"]')
      .getByRole("button");
    await expect(headerKeys).toHaveCount(3);
    await expect(headerKeys.nth(0)).toHaveAccessibleName("Back to board");
    await expect(headerKeys.nth(1)).toHaveAccessibleName("Card actions");
    await expect(headerKeys.nth(2)).toHaveAccessibleName("Hide header");
    await expect(
      detail.getByRole("button", { name: /delete|archive/i }),
    ).toHaveCount(0);
    const actions = headerKeys.nth(1);
    expect(
      (await actions.boundingBox())?.height ?? 0,
      "a 44pt target",
    ).toBeGreaterThanOrEqual(44);

    await actions.click();
    const menu = page.getByRole("menu");
    await expect(menu).toBeVisible();
    await page.screenshot({
      path: testInfo.outputPath(`delete-place-${testInfo.project.name}.png`),
    });

    // One tap asks; it deletes nothing.
    await menu.getByRole("menuitem", { name: "Delete…" }).click();
    const ask = page.getByRole("alertdialog", {
      name: `Delete “${card.title}”?`,
    });
    await expect(ask).toBeVisible();
    expect(
      (await board(page)).free_cards.some((c) => c.id === card.id),
      "one tap deletes nothing",
    ).toBe(true);
    await expect(ask).toContainText("You lose the card.");
    await expect(ask).toContainText(
      "Its questions, answers, comments and outcomes go with it.",
    );
    await expect(ask).toContainText("On it now: 1 question (1 still open).");
    await expect(ask).toContainText("This can't be undone.");
    const cancel = ask.getByRole("button", { name: "Cancel" });
    const confirm = ask.getByRole("button", { name: "Delete card" });
    // The safe choice holds focus, so Enter alone never deletes.
    await expect(cancel).toBeFocused();
    for (const button of [cancel, confirm]) {
      // Polled: the dialog grows to its size as it opens.
      await expect
        .poll(async () => (await button.boundingBox())?.height ?? 0, {
          message: "a 44pt target",
        })
        .toBeGreaterThanOrEqual(44);
    }
    // The filled button is the safe one; the one that destroys is outlined.
    await expect(cancel).toHaveAttribute("data-variant", "default");
    await expect(confirm).toHaveAttribute("data-variant", "outline");
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .include('[role="alertdialog"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`delete-ask-${testInfo.project.name}.png`),
    });

    // Escape cancels, and the card is still there.
    await page.keyboard.press("Escape");
    await expect(ask).toBeHidden();
    await expect(detail).toBeVisible();
    expect(
      (await board(page)).free_cards.some((c) => c.id === card.id),
      "Escape deletes nothing",
    ).toBe(true);
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a column shows its declared words, never its id", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    const declared = (await board(page)).columns.find(
      (c) => c.name === card.column,
    );
    expect(card.column).toBe("waiting_on_human");
    expect(declared?.label, "the declaration carries the words").toBe(
      "Waiting on you",
    );

    await page.goto(KANBAN_URL);
    const column = page.locator(`[data-column="${card.column}"]`);
    await expect(column).toBeVisible({ timeout: 30_000 });
    await expect(column).toHaveAccessibleName("Waiting on you");
    await expect(column.locator("[data-column-label]")).toHaveText(
      "Waiting on you",
    );
    // No column on the board is headed by an id with an underscore in it.
    const heads = await page
      .locator("[data-column] [data-column-label]")
      .allTextContents();
    expect(heads).toEqual([
      "Backlog",
      "Ready",
      "Running",
      "Blocked",
      "Waiting on you",
      "Failed",
      "Skipped",
      "Done",
    ]);
    await column.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(
        `column-label-board-${testInfo.project.name}.png`,
      ),
    });

    await page.locator(`[data-board-card-id="${card.id}"]`).click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail.locator('[data-slot="card-description"]')).toHaveText(
      "In Waiting on you",
    );
    await expect(page.getByText("waiting_on_human")).toHaveCount(0);
    await page.screenshot({
      path: testInfo.outputPath(
        `column-label-card-${testInfo.project.name}.png`,
      ),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * A card entering a column that needs the developer asks him in its own
   * title and text (`card_question_text`). Those show once, in the header and
   * its Details (DL-521 item 11), so the box says the card is the question.
   * The card is this case's own and is never answered.
   */
  test("a question asked in the card's own words says the card is the question", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const project = testInfo.project.name;
    const key = `e2e-own-words-${project}-${Date.now().toString(36)}`;
    const TITLE = `Pick the retry policy ${project}`;
    const BODY = "The embedding step fails loud when the provider is down.";
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "backlog",
      title: TITLE,
      body: BODY,
    }) as { node_id: string };
    // The shape a needs-you column raises: the card's title, the card's text.
    workWrite("hylla_question_ask", {
      card_id: key,
      author: "e2e-orchestrator",
      title: TITLE,
      body: BODY,
    });

    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    const question = detail.getByRole("listitem", { name: TITLE });
    const said = question.getByText("The card above is the question.");
    await expect(said).toBeVisible();
    const box = question.getByRole("textbox", {
      name: `Your answer to: ${TITLE}`,
    });
    const saidAt = await said.boundingBox();
    const boxAt = await box.boundingBox();
    expect(saidAt?.y ?? 1e9, "said above the box").toBeLessThan(boxAt?.y ?? 0);
    // Nothing copied: one title, one Details.
    await expect(detail.getByText(TITLE, { exact: true })).toHaveCount(1);
    await detail.getByText("Details", { exact: true }).click();
    await expect(detail.getByText(BODY, { exact: true })).toHaveCount(1);
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await question.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(`own-words-${project}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * The card's title over other words: those words are the question, so the
   * box shows them and never also says the card is the question.
   */
  test("a question with the card's title but its own text shows its own words", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const project = testInfo.project.name;
    const key = `e2e-own-text-${project}-${Date.now().toString(36)}`;
    const TITLE = `Pick the retry policy ${project}`;
    const BODY = "The embedding step fails loud when the provider is down.";
    const ASKS = "Retry three times, or fail at once?";
    const MORE = "Three tries hide a short outage; failing at once shows it.";
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "backlog",
      title: TITLE,
      body: BODY,
    }) as { node_id: string };
    workWrite("hylla_question_ask", {
      card_id: key,
      author: "e2e-orchestrator",
      title: TITLE,
      body: `${ASKS}\n\n${MORE}`,
    });

    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    const question = detail.getByRole("listitem", { name: ASKS });
    await expect(question.getByText(ASKS, { exact: true })).toBeVisible();
    await expect(
      detail.getByText("The card above is the question."),
    ).toHaveCount(0);
    await expect(
      question.getByRole("textbox", { name: `Your answer to: ${ASKS}` }),
    ).toBeVisible();
    await question.getByText("Show full question").click();
    await expect(question.getByText(MORE, { exact: true })).toBeVisible();
    // The card's own words still show once.
    await expect(detail.getByText(TITLE, { exact: true })).toHaveCount(1);
    await detail.getByText("Details", { exact: true }).click();
    await expect(detail.getByText(BODY, { exact: true })).toHaveCount(1);
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await question.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(`own-text-${project}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /** An answered question in the card's own words points at nothing. */
  test("an answered question in the card's own words drops the pointer", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const project = testInfo.project.name;
    const key = `e2e-own-answered-${project}-${Date.now().toString(36)}`;
    const TITLE = `Pick the retry policy ${project}`;
    const BODY = "The embedding step fails loud when the provider is down.";
    const ANSWER = "Fail at once.";
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "backlog",
      title: TITLE,
      body: BODY,
    }) as { node_id: string };
    const asked = workWrite("hylla_question_ask", {
      card_id: key,
      author: "e2e-orchestrator",
      title: TITLE,
      body: BODY,
    }) as { node_id: string };
    workWrite("hylla_question_answer", {
      question_id: asked.node_id,
      author: "e2e-orchestrator",
      body: ANSWER,
    });

    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    const question = detail.getByRole("listitem", { name: TITLE });
    await expect(question.getByText(ANSWER, { exact: true })).toBeVisible();
    await expect(question.getByText(/^Answered · asked by/)).toBeVisible();
    await expect(
      detail.getByText("The card above is the question."),
    ).toHaveCount(0);
    await expect(detail.getByText(TITLE, { exact: true })).toHaveCount(1);
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await question.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(`own-answered-${project}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
