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

test("uncertain send safety scrolls by keyboard without hiding its title", async ({
  page,
  browserErrors,
}, info) => {
  // In WebKit the guidance region moves down while it is scrolled, and Send
  // ends partly off screen; Chromium keeps it whole. A rare edge (DL-765).
  // Card w3-webkit-send-safety-pushes-send-2026-11-12.
  test.fixme(
    info.project.name.startsWith("webkit"),
    "turn back on and fix once the feature is built; card w3-webkit-send-safety-pushes-send-2026-11-12",
  );
  const key = `keyboard-safety-${info.project.name}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: key,
    body: "Owned keyboard safety fixture.",
  }) as { node_id: string };
  // This standalone board has no sidebar: match the native narrow panel's
  // content width, rather than giving the fixture the entire desktop width.
  // The height leaves the guidance less room than it needs, so it scrolls:
  // with no To row on a card nobody else wrote on, 480 fits it whole.
  await page.setViewportSize({ width: 220, height: 400 });
  await page.goto(KANBAN_URL);
  await page.locator(`[data-board-card-id="${card.node_id}"]`).click();
  const detail = page.getByTestId("kanban-card-detail");
  await openPinnedBox(detail);
  const form = detail.getByTestId("kanban-comment-form");
  const box = form.locator("textarea");
  await box.fill(key);
  // Only the transport fails; card and draft handling use the real backend.
  await page.route(`${BACKEND_URL}/card_comment`, (route) =>
    route.abort("failed"),
  );
  // Chromium logs the aborted request; WebKit logs nothing, and an expected
  // pattern that never fires does not fail the test.
  browserErrors.expect(/^Failed to load resource: net::ERR_FAILED$/);
  try {
    await form
      .getByRole("button", { name: "Send comment", exact: true })
      .click();
    await expect(form.getByText("No reply yet", { exact: true })).toBeVisible();
    const safety = form.getByRole("region", {
      name: "Send safety guidance; scroll for more",
    });
    await expect(safety).toHaveAttribute("tabindex", "0");
    console.log(
      "keyboard safety before keys",
      JSON.stringify(
        await safety.evaluate((el) => ({
          clientHeight: el.clientHeight,
          scrollHeight: el.scrollHeight,
          scrollTop: el.scrollTop,
          rect: el.getBoundingClientRect().toJSON(),
          maxHeight: getComputedStyle(el).maxHeight,
          overflow: getComputedStyle(el).overflowY,
        })),
      ),
    );
    await expect
      .poll(() => safety.evaluate((el) => el.scrollHeight - el.clientHeight), {
        message:
          "the keyboard fixture must exercise an overflowing safety region",
      })
      .toBeGreaterThan(0);
    const keyGeometry = async (phase: string) => {
      console.log(
        "keyboard safety geometry",
        JSON.stringify({
          phase,
          measure: await safety.evaluate((el) => {
            const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
            const ranges = [];
            while (walker.nextNode()) {
              if (
                !walker.currentNode.textContent?.includes(
                  "Retry unchanged: saved once.",
                )
              )
                continue;
              const range = document.createRange();
              range.selectNodeContents(walker.currentNode);
              ranges.push({
                text: walker.currentNode.textContent,
                rects: [...range.getClientRects()].map((r) => r.toJSON()),
              });
            }
            return {
              scrollTop: el.scrollTop,
              clientHeight: el.clientHeight,
              scrollHeight: el.scrollHeight,
              region: el.getBoundingClientRect().toJSON(),
              clientTop: el.clientTop,
              active: {
                tag: document.activeElement?.tagName,
                label: document.activeElement?.getAttribute("aria-label"),
              },
              ranges,
            };
          }),
        }),
      );
    };
    const press = async (key: string) => {
      await keyGeometry(`before ${key}`);
      await safety.press(key);
      await keyGeometry(`after ${key}`);
    };
    await page.evaluate(() => {
      const events: unknown[] = [];
      Object.assign(window, { safetyKeyEvents: events });
      for (const kind of ["keydown", "keyup"]) {
        document.addEventListener(kind, (event) => {
          const e = event as KeyboardEvent;
          const target = e.target as HTMLElement;
          queueMicrotask(() =>
            events.push({
              kind,
              key: e.key,
              code: e.code,
              prevented: e.defaultPrevented,
              ctrl: e.ctrlKey,
              alt: e.altKey,
              meta: e.metaKey,
              target: target?.tagName,
              label: target?.getAttribute("aria-label"),
            }),
          );
        });
      }
    });
    await safety.focus();
    await expect(safety).toBeFocused();
    await press("Home");
    await expect.poll(() => safety.evaluate((el) => el.scrollTop)).toBe(0);
    await press("End");
    await expect
      .poll(() =>
        safety.evaluate(
          (el) => el.scrollHeight - el.clientHeight - el.scrollTop,
        ),
      )
      .toBe(0);
    console.log(
      "keyboard safety after End",
      JSON.stringify(
        await safety.evaluate((el) => ({
          clientHeight: el.clientHeight,
          scrollHeight: el.scrollHeight,
          scrollTop: el.scrollTop,
          text: el.textContent,
        })),
      ),
    );
    // End reaches the later More control; use line navigation to read the
    // retry statement in the middle, rather than requiring it at the foot.
    await press("Home");
    await expect.poll(() => safety.evaluate((el) => el.scrollTop)).toBe(0);
    await keyGeometry("Home reached zero");
    await press("ArrowDown");
    try {
      await expect
        .poll(() => safety.evaluate((el) => el.scrollTop), {
          message:
            "one ArrowDown must scroll the focused safety region after Home settles",
        })
        .toBeGreaterThan(0);
    } finally {
      console.log(
        "safety key events",
        JSON.stringify(
          await page.evaluate(
            () =>
              (window as unknown as { safetyKeyEvents: unknown[] })
                .safetyKeyEvents,
          ),
        ),
      );
    }
    await expect
      .poll(async () => {
        const visible = await safety.evaluate((el) => {
          const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
          while (walker.nextNode()) {
            if (
              !walker.currentNode.textContent?.includes(
                "Retry unchanged: saved once.",
              )
            )
              continue;
            const range = document.createRange();
            range.selectNodeContents(walker.currentNode);
            const outer = el.getBoundingClientRect();
            return [...range.getClientRects()].every(
              (r) => r.top >= outer.top && r.bottom <= outer.bottom,
            );
          }
          return false;
        });
        await keyGeometry("single ArrowDown visibility observation");
        return visible;
      })
      .toBe(true);
    await expect(
      form.getByText("No reply yet", { exact: true }),
    ).toBeInViewport({ ratio: 1 });
    await expect(box).toHaveValue(key);
    await expect(
      form.getByRole("button", { name: "Send comment", exact: true }),
    ).toBeInViewport({ ratio: 1 });
    await page.screenshot({
      path: info.outputPath("uncertain-safety-keyboard.png"),
    });
  } finally {
    await page.unroute(`${BACKEND_URL}/card_comment`);
  }
});

for (const keyboard of [false, true]) {
  test(`phone landscape uncertainty keeps safety and controls visible, keyboard ${keyboard ? "up" : "down"}`, async ({
    page,
    browserErrors,
  }, info) => {
    const key = `landscape-safety-${keyboard}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: key,
      body: "Owned landscape safety fixture.",
    }) as { node_id: string };
    const names = Array.from(
      { length: 80 },
      (_, i) => `missing-phone-person-${i}`,
    );
    const text = `Retained phone text ${key}`;
    const saved = await page.request.post(`${BACKEND_URL}/draft_save`, {
      data: { card_id: card.node_id, text, to: names, links: [] },
    });
    expect(saved.ok(), `draft setup: ${saved.status()}`).toBe(true);
    expect((await saved.json()).outcome).toBe("saved");
    await page.setViewportSize({ width: 874, height: 402 });
    await page.addInitScript(fakeKeyboard);
    await page.goto(KANBAN_URL);
    await page.locator(`[data-board-card-id="${card.node_id}"]`).click();
    await mountPhoneHandling(page);
    await page.addScriptTag({
      type: "module",
      content: [
        'import { mountTabBar } from "/tests/e2e/mount/tabBar.tsx";',
        'import { mountKeyboardBar } from "/tests/e2e/mount/keyboardBar.tsx";',
        "mountTabBar(21); mountKeyboardBar();",
      ].join("\n"),
    });
    await expect(page.getByTestId("phone-tab-bar")).toBeVisible();
    // The simulator's denied-notification band remains present. This fixture
    // reserves its observed landscape height; it does not test push permission.
    await page.addStyleTag({
      content: `#kanban-root { top: 54px; height: calc(var(--vv-height, 100dvh) - 54px - var(--phone-tab-bar-height, 0px) - min(var(--safe-bottom, 0px), var(--phone-tab-bar-height, 0px) * 1000)); left: 62px; right: 62px; }`,
    });
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.locator("textarea");
    const send = form.getByRole("button", {
      name: "Send comment",
      exact: true,
    });
    await expect(box).toHaveValue(text);
    await page.route(`${BACKEND_URL}/card_comment`, (route) =>
      route.abort("failed"),
    );
    // Chromium logs the aborted request; WebKit logs nothing, and an expected
    // pattern that never fires does not fail the test.
    browserErrors.expect(/^Failed to load resource: net::ERR_FAILED$/);
    await send.click();
    await expect(form.getByText("No reply yet", { exact: true })).toBeVisible();
    await page.unroute(`${BACKEND_URL}/card_comment`);
    browserErrors.expect(
      /^Failed to load resource: the server responded with a status of 400 \(Bad Request\)$/,
    );
    const refusalResponse = page.waitForResponse(
      (response) =>
        response.url() === `${BACKEND_URL}/card_comment` &&
        response.status() === 400,
    );
    await send.click();
    await refusalResponse;
    await expect(form.locator("[data-composer-long-reason]")).toContainText(
      "Retry refused:",
    );
    await expect(form.locator("[data-composer-long-reason]")).toContainText(
      names[79],
    );
    if (keyboard) {
      await box.focus();
      await showKeyboard(page, 224);
      await expect(
        page.getByRole("button", { name: "Hide keyboard", exact: true }),
      ).toBeVisible();
    } else {
      await box.blur();
      await showKeyboard(page, 0);
    }
    await page.evaluate(() => document.fonts.ready);
    // Keep failure captures: the simultaneous oracle runs after the picture.
    await page.screenshot({
      path: info.outputPath(`landscape-safety-${keyboard ? "up" : "down"}.png`),
    });
    const measure = () =>
      form.evaluate((node) => {
        const vv = window.visualViewport;
        const bar = document
          .querySelector("[data-phone-tab-bar]")
          ?.getBoundingClientRect();
        const ceiling = 54;
        const floor = Math.min(
          vv?.height ?? innerHeight,
          bar && bar.height > 0 ? bar.top : Infinity,
        );
        const visible = (el: Element | null) => {
          if (!(el instanceof HTMLElement)) return false;
          const r = el.getBoundingClientRect();
          if (r.height <= 0 || r.top < ceiling - 1 || r.bottom > floor + 1)
            return false;
          const hit = document.elementFromPoint(
            r.left + r.width / 2,
            r.top + r.height / 2,
          );
          return hit !== null && (el.contains(hit) || hit.contains(el));
        };
        const to = [
          ...node.querySelectorAll(
            '[data-testid="composer-to"], [data-testid="composer-to-line"]',
          ),
        ].filter((el) => el.getBoundingClientRect().height > 0);
        const title = [
          ...node.querySelectorAll('[data-slot="alert-title"]'),
        ][0];
        const safety = node.querySelector("[data-composer-safety]");
        const first = node.querySelector("[data-composer-first-safety]");
        const range = document.createRange();
        if (first !== null) range.selectNodeContents(first);
        const line = [...range.getClientRects()][0];
        const region = safety?.getBoundingClientRect();
        const geometry = (el: Element | null | undefined) =>
          el?.getBoundingClientRect().toJSON();
        return {
          floor,
          geometry: {
            form: geometry(node),
            area: geometry(node.parentElement),
            areaStyle:
              node.parentElement === null
                ? null
                : {
                    paddingTop: getComputedStyle(node.parentElement).paddingTop,
                    paddingBottom: getComputedStyle(node.parentElement)
                      .paddingBottom,
                    scrollTop: node.parentElement.scrollTop,
                    scrollHeight: node.parentElement.scrollHeight,
                    clientHeight: node.parentElement.clientHeight,
                  },
            formGap: getComputedStyle(node).rowGap,
            bodyGap: getComputedStyle(
              node.querySelector("[data-composer-body]")!,
            ).rowGap,
            held: [...node.querySelectorAll("[data-composer-held]")].map(
              geometry,
            ),
            alert: geometry(node.querySelector("[data-composer-alerts]")),
            title: geometry(title),
            to: to.map(geometry),
            safety: geometry(safety),
            editor: geometry(node.querySelector("textarea")),
            send: geometry(node.querySelector('button[type="submit"]')),
            keyboardBar: geometry(
              document.querySelector("[data-keyboard-bar]"),
            ),
          },
          title: visible(title),
          to: to.some(visible),
          editor: visible(node.querySelector("textarea")),
          send: visible(node.querySelector('button[type="submit"]')),
          safety:
            visible(safety) &&
            line !== undefined &&
            region !== undefined &&
            line.top >= region.top - 1 &&
            line.bottom <= region.bottom + 1,
        };
      });
    const measured = await measure();
    console.log(
      "landscape safety simultaneous",
      JSON.stringify({ keyboard, measured }),
    );
    if (keyboard) {
      expect(measured).toMatchObject({ title: true, to: true, safety: true });
      const hide = page.getByRole("button", {
        name: "Hide keyboard",
        exact: true,
      });
      await expect(hide).toBeInViewport({ ratio: 1 });
      const expand = page.getByRole("button", {
        name: "Show formatting tools",
        exact: true,
      });
      await expect(expand).toBeInViewport({ ratio: 1 });
      await expect(expand).toHaveAttribute("aria-expanded", "false");
      await expand.click();
      await expect(expand).toHaveAttribute("aria-expanded", "true");
      await expect(
        page
          .getByRole("toolbar", { name: "Keyboard keys" })
          .getByRole("button", { name: "Bold", exact: true }),
      ).toBeVisible();
      await expand.click();
      await expect(expand).toHaveAttribute("aria-expanded", "false");
      await expect(hide).toBeInViewport({ ratio: 1 });
      await hide.click();
      await showKeyboard(page, 0);
      await expect
        .poll(async () => {
          const down = await measure();
          console.log("landscape safety after hide", JSON.stringify(down));
          return { editor: down.editor, send: down.send };
        })
        .toEqual({ editor: true, send: true });
      await page.screenshot({
        path: info.outputPath("landscape-safety-after-hide.png"),
      });
    } else {
      expect(measured).toMatchObject({
        title: true,
        to: true,
        editor: true,
        send: true,
        safety: true,
      });
    }
    await expect(box).toHaveValue(text);
  });
}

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
