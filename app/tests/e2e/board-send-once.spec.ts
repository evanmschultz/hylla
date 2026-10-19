import type { Locator, Page } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { expect, test } from "./strict-page";
import { workWrite } from "./work-writes";

/**
 * ONE PRESS OF SEND SENDS THE REPLY, ONCE, against the LIVE devserver
 * (HYLLA.md §9). The developer had to press Send twice on a card, and a long
 * reply looked sent when it was not.
 *
 * A mouse press is the engine's own: down, up, click, with focus kept in the
 * box.
 * A finger's tap is the press and the lift with no click after them, which is
 * how iOS WebKit delivered taps on the terminal's keys: no desktop browser
 * raises a phone's keyboard or holds a click back, so the tap is dispatched
 * as WebKit delivers it there. The keyboard is a stand-in
 * (`fake-keyboard.ts` says what it cannot show).
 *
 * Every case mints its OWN card, keyed by project and case.
 */

const KANBAN_URL = "/kanban.html";
const ORCH = "e2e-orchestrator";
const ASKED = "Ship the board today?";
const SENT = "Sent. Your reply is on the board.";

interface Minted {
  nodeId: string;
  questionId: string;
}

/** A card with one open question, made by the orchestrator. */
function mint(project: string, what: string): Minted {
  const key = `e2e-send-once-${what}-${project}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `Send once: ${what}`,
    body: "Minted by board-send-once.spec.ts.",
  }) as { node_id: string };
  const question = workWrite("hylla_question_ask", {
    card_id: key,
    author: ORCH,
    title: ASKED,
    body: "Say whether the board ships today.",
  }) as { node_id: string };
  return { nodeId: card.node_id, questionId: question.node_id };
}

/** The answers the board holds for `card`'s question, by their words. */
async function answersOnBoard(page: Page, card: Minted): Promise<string[]> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  const board = (await res.json()) as {
    free_cards: {
      id: string;
      questions: { id: string; answers: { body: string }[] }[];
    }[];
  };
  const q = board.free_cards
    .find((c) => c.id === card.nodeId)
    ?.questions.find((x) => x.id === card.questionId);
  if (q === undefined) throw new Error(`${card.nodeId} is not on the board`);
  return q.answers.map((a) => a.body);
}

/** Every answer POST the page makes. */
function countSends(page: Page): () => number {
  let sends = 0;
  page.on("request", (r) => {
    if (r.method() === "POST" && r.url().endsWith("/card_answer")) sends += 1;
  });
  return () => sends;
}

async function openCard(
  page: Page,
  card: Minted,
  phone: boolean,
): Promise<{ detail: Locator; box: Locator }> {
  if (phone) await page.addInitScript(fakeKeyboard);
  await page.goto(KANBAN_URL);
  const opener = page.locator(`[data-board-card-id="${card.nodeId}"]`);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  const box = detail.getByRole("textbox", { name: `Your reply to: ${ASKED}` });
  // The box starts folded (DL-605 item 3); the person opens it and moves in.
  await openPinnedBox(detail);
  await box.click();
  await expect(box).toBeFocused();
  if (phone) {
    await mountPhoneHandling(page);
    await page.addScriptTag({
      type: "module",
      content:
        'import { mountKeyboardBar } from "/tests/e2e/mount/keyboardBar.tsx"; mountKeyboardBar();',
    });
    await expect(page.getByTestId("keyboard-bar-host")).toBeAttached();
    // The reader taps the box, and the keyboard comes up under it.
    await box.blur();
    await box.click();
    const size = page.viewportSize();
    if (!size) throw new Error("no viewport");
    await showKeyboard(page, Math.round(size.height * 0.4));
  }
  return { detail, box };
}

/** A finger's press and lift on `el`, with no click after them. */
async function tapNoClick(el: Locator): Promise<void> {
  await el.evaluate((node) => {
    const r = node.getBoundingClientRect();
    const at = {
      clientX: r.left + r.width / 2,
      clientY: r.top + r.height / 2,
      bubbles: true,
      cancelable: true,
      composed: true,
      pointerId: 11,
      pointerType: "touch",
      isPrimary: true,
    };
    node.dispatchEvent(new PointerEvent("pointerdown", at));
    node.dispatchEvent(new PointerEvent("pointerup", at));
    node.dispatchEvent(
      new Event("touchend", { bubbles: true, cancelable: true }),
    );
  });
}

/** A long reply, as the one that looked sent and was not. */
const LONG = Array.from(
  { length: 14 },
  (_, i) => `Point ${i + 1}: the board ships once this line is read.`,
).join("\n");

async function sentOnce(
  page: Page,
  detail: Locator,
  card: Minted,
  sends: () => number,
  text: string,
): Promise<void> {
  const item = detail.locator(`[data-question-id="${card.questionId}"]`);
  await expect(item.getByTestId("kanban-answer-sent")).toHaveText(SENT, {
    timeout: 15_000,
  });
  // Wholly in what shows: inside the card's scrolling body, above any
  // keyboard, not cut by the header that comes back over it.
  await expect
    .poll(() =>
      item.getByTestId("kanban-answer-sent").evaluate((line) => {
        const body = line.closest('[data-testid="kanban-card-body"]');
        if (body === null) return "outside the card's body";
        const l = line.getBoundingClientRect();
        const b = body.getBoundingClientRect();
        const vv = window.visualViewport;
        const keyboardTop = vv ? vv.offsetTop + vv.height : innerHeight;
        const bottom = Math.min(b.bottom, keyboardTop);
        return l.top >= b.top - 0.5 && l.bottom <= bottom + 0.5
          ? "shown"
          : JSON.stringify({ line: [l.top, l.bottom], shown: [b.top, bottom] });
      }),
    )
    .toBe("shown");
  // The pinned box no longer replies to it: with no other question open, it
  // is the card's comment box.
  await expect(
    detail.getByRole("textbox", { name: `Your reply to: ${ASKED}` }),
  ).toHaveCount(0);
  await expect(detail.getByRole("textbox", { name: "Comment" })).toBeVisible();
  await expect.poll(() => answersOnBoard(page, card)).toEqual([text]);
  // Long enough for a second send that was coming to have come.
  await page.waitForTimeout(500);
  expect(sends()).toBe(1);
}

test.describe("one press of Send sends, once (live devserver)", () => {
  test("a mouse press on Send reply sends a long reply once", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const sends = countSends(page);
    const card = mint(testInfo.project.name, "mouse");
    const { detail, box } = await openCard(page, card, false);
    await box.fill(LONG);
    const send = detail.getByRole("button", { name: "Send reply" });
    await send.scrollIntoViewIfNeeded();
    const r = await send.boundingBox();
    if (r === null) throw new Error("Send reply is not laid out");
    // A person's press: down, a moment held, up.
    await page.mouse.move(r.x + r.width / 2, r.y + r.height / 2);
    await page.mouse.down();
    await page.waitForTimeout(120);
    await page.mouse.up();
    await sentOnce(page, detail, card, sends, LONG);
    await page.screenshot({
      path: testInfo.outputPath(`send-once-mouse-${testInfo.project.name}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  // The box is held, read-only, while its text is sent. axe judges a
  // read-only box as it would any text, so its words keep AA contrast for
  // the whole send, not only once it lands.
  test("while a reply is being sent, the held box's text keeps AA contrast", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = mint(testInfo.project.name, "held-contrast");
    let release: () => void = () => {};
    const released = new Promise<void>((r) => {
      release = r;
    });
    await page.route("**/card_answer", async (route) => {
      await released;
      await route.continue();
    });
    const phone = !/1280x800/.test(testInfo.project.name);
    const { detail, box } = await openCard(page, card, phone);
    const words = "Yes. Ship it today.";
    await page.keyboard.type(words);
    const send = detail.getByRole("button", { name: "Send reply" });
    await expect(send).toBeEnabled();
    if (phone) await tapNoClick(send);
    else await send.click();
    await expect(box).toHaveAttribute("aria-busy", "true");
    await expect(box).toHaveValue(words);
    const scan = await new AxeBuilder({ page })
      .include("[data-composer-box]")
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    await page.screenshot({
      path: testInfo.outputPath(
        `send-held-contrast-${testInfo.project.name}.png`,
      ),
    });
    // The scan ran against the held box, not one already sent and cleared.
    await expect(box).toHaveAttribute("aria-busy", "true");
    expect(scan.violations, JSON.stringify(scan.violations, null, 2)).toEqual(
      [],
    );
    // And it judged the box's own text: a scan that read nothing passes too.
    const boxId = `#${await box.getAttribute("id")}`;
    const judged = [...scan.passes, ...scan.violations]
      .filter((r) => r.id === "color-contrast")
      .flatMap((r) => r.nodes.map((n) => String(n.target[0])));
    expect(judged, "axe judged no contrast for the held box").toContain(boxId);
    release();
    const item = detail.locator(`[data-question-id="${card.questionId}"]`);
    await expect(item.getByTestId("kanban-answer-sent")).toHaveText(SENT, {
      timeout: 15_000,
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  // A second press on Send while the first send is still on its way, as an
  // impatient person makes one. Through to what is under Send, it would take
  // focus out of the box, and the phone's keyboard with it. The press is the
  // engine's own, so its default, moving focus, is what is judged.
  test("a second press on Send while the reply is sent keeps focus in the box and sends nothing more", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const sends = countSends(page);
    const card = mint(testInfo.project.name, "second-press");
    let release: () => void = () => {};
    const released = new Promise<void>((r) => {
      release = r;
    });
    await page.route("**/card_answer", async (route) => {
      await released;
      await route.continue();
    });
    const phone = !/1280x800/.test(testInfo.project.name);
    const { detail, box } = await openCard(page, card, phone);
    const words = "Yes. Ship it today.";
    await page.keyboard.type(words);
    const send = detail.getByRole("button", { name: "Send reply" });
    if (phone) await tapNoClick(send);
    else await send.click();
    await expect(box).toHaveAttribute("aria-busy", "true");
    await expect(box).toBeFocused();
    // Its words say it is sending: found by what it is, not by them.
    const sending = detail.locator('[data-composer] button[type="submit"]');
    await expect(sending).toHaveCount(1);

    const r = await sending.boundingBox();
    if (r === null) throw new Error("Send reply is not laid out");
    await page.mouse.move(r.x + r.width / 2, r.y + r.height / 2);
    await page.mouse.down();
    await page.waitForTimeout(120);
    await page.mouse.up();
    await expect(box).toBeFocused();
    await expect(box).toHaveAttribute("aria-busy", "true");
    // Said as not pressable while it sends, to a screen reader too.
    await expect(sending).toHaveAttribute("aria-disabled", "true");

    release();
    await sentOnce(page, detail, card, sends, words);
    await page.screenshot({
      path: testInfo.outputPath(
        `send-second-press-${testInfo.project.name}.png`,
      ),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  // The card's own Send is its only one (DL-497): the bar above the keyboard
  // carries none.
  test("a finger's tap on Send reply, keyboard up, sends once though no click follows", async ({
    page,
  }, testInfo) => {
    test.skip(
      /1280x800/.test(testInfo.project.name),
      "a phone's keyboard is judged at the phone and tablet sizes",
    );
    const errors = collectBrowserErrors(page);
    const sends = countSends(page);
    const card = mint(testInfo.project.name, "tap-form");
    const { detail } = await openCard(page, card, true);
    await page.keyboard.type("Yes. Ship it today.");
    await expect(
      page.getByRole("toolbar", { name: "Keyboard keys" }).getByRole("button", {
        name: /send/i,
      }),
    ).toHaveCount(0);
    const send = detail.getByRole("button", { name: "Send reply" });
    await expect(send).toBeEnabled();
    await tapNoClick(send);
    await sentOnce(page, detail, card, sends, "Yes. Ship it today.");
    await page.screenshot({
      path: testInfo.outputPath(
        `send-once-tap-form-${testInfo.project.name}.png`,
      ),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
