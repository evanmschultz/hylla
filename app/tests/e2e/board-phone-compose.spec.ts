import { mkdirSync, realpathSync, rmSync } from "node:fs";
import path from "node:path";
import type { Locator } from "@playwright/test";
import { transitionsDone } from "./a11y-ipc";
import {
  AxeBuilder,
  focusState,
  hasVisibleIndicator,
  snapshotRest,
} from "./a11y-scan";
import { backendRoute } from "./backend";
import { openPinnedBox } from "./card-box";
import { entryHeadClashes } from "./entry-head";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { foldBarFaults } from "./fold-bars";
import { pressOn } from "./press-on";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";
import { workWrite, workWrites } from "./work-writes";

/**
 * THE BOARD'S ONE COMPOSER ON A PHONE-SIZED SCREEN, against the live
 * devserver: a new card's form stays usable with the keyboard up, the "+"
 * says why it is held back before anything is picked, a refused file is said
 * above the box, and every fold on a card is the one fold arrow (DL-546
 * item 1).
 *
 * The keyboard is the stand-in in `fake-keyboard.ts`: it shows what the page
 * does when the visual viewport shortens, never WebKit's own focus scroll.
 * The paired simulator is the proof of that.
 */

const ORCH = "e2e-orchestrator";
const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
/** A phone keyboard's height at 375x667 with its suggestion bar. */
const KEYBOARD_PX = 304;

function phoneOnly(info: TestInfo): void {
  test.skip(
    !/375x667/.test(info.project.name),
    "judged at the phone size, with the stand-in keyboard",
  );
}

const made: string[] = [];
test.afterEach(() => {
  for (const dir of made.splice(0))
    rmSync(dir, { recursive: true, force: true });
});

/** A git repository of this test's own inside the devserver's open folder. */
function repo(info: TestInfo): { root: string; work: string } {
  const open = process.env.HYLLA_E2E_OPEN_DIR;
  if (open === undefined) throw new Error("HYLLA_E2E_OPEN_DIR is unset");
  const dir = path.join(
    realpathSync(open),
    `phone-compose-${info.project.name}-${info.testId}-${info.retry}`,
  );
  made.push(dir);
  const root = path.join(dir, "project");
  mkdirSync(path.join(root, ".git"), { recursive: true });
  mkdirSync(path.join(root, "src"), { recursive: true });
  return { root, work: path.join(root, "src") };
}

/** The open question a card minted with one asks. */
const ASKED = "Which way round does it go?";

/**
 * A card with two comments, one plain and one in Markdown, and Details; with
 * `ask`, an open question too, which its pinned box then replies to.
 */
function mint(info: TestInfo, ask = false): string {
  // The test's own id too: tests of one project run side by side.
  const key = `e2e-phone-compose-${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `Phone compose ${info.project.name}`,
    body: "The card's own words, folded until asked for.",
  }) as { node_id: string };
  // A comment is a card's own agent's: each is written by a serve pinned to
  // the card and that agent.
  for (const [agentId, body] of [
    ["e2e-builder", "Plain words only."],
    ["e2e-reviewer", "Some **bold** words."],
  ] as const) {
    workWrites(
      [["hylla_card_comment", { card_id: key, agent_id: agentId, body }]],
      { cardKey: key, agentId },
    );
  }
  if (ask)
    workWrite("hylla_question_ask", {
      card_id: key,
      author: ORCH,
      title: ASKED,
      body: "Say which way round it goes.",
    });
  return card.node_id;
}

async function picture(page: Page, info: TestInfo, name: string) {
  await transitionsDone(page);
  await page.screenshot({
    path: info.outputPath(`${name}-${info.project.name}.png`),
  });
}

/** Whether `el` lies within what the keyboard leaves on screen. */
async function aboveKeyboard(page: Page, testId: string, role?: string) {
  return page.evaluate(
    ([id, r]) => {
      const scope = document.querySelector(`[data-testid="${id}"]`);
      const el = r === undefined ? scope : scope?.querySelector(r);
      if (!el) return null;
      const box = el.getBoundingClientRect();
      const vv = window.visualViewport;
      const bottom = vv ? vv.offsetTop + vv.height : window.innerHeight;
      return box.top >= 0 && box.bottom <= bottom + 0.5;
    },
    [testId, role] as const,
  );
}

/**
 * How far an iPhone 17's pinned box area, with the keyboard and the keys bar
 * over it up, fell short of a refused draft's alert, the box and Send: the
 * alert's top border went under the held "To" line by about this much.
 */
const PHONE_SHORT_PX = 8;

/**
 * Has the devserver refuse each draft save while `refuse` holds: the save is
 * sent for a card that is not on the board, and its own answer comes back.
 * Otherwise the save goes through to the real card. `refused` counts the
 * refusals answered. While `hold` is set, each save waits unanswered until
 * `release`: the refusal shown stays, and no new one comes.
 */
interface DraftSaves {
  refuse: boolean;
  refused: number;
  hold: boolean;
  release: () => void;
}

async function refuseDraftSaves(
  page: Page,
  info: TestInfo,
): Promise<DraftSaves> {
  const waiting: (() => void)[] = [];
  const saves: DraftSaves = {
    refuse: true,
    refused: 0,
    hold: false,
    release: () => {
      saves.hold = false;
      for (const go of waiting.splice(0)) go();
    },
  };
  await page.route(backendRoute("/draft_save"), async (route) => {
    if (saves.hold) await new Promise<void>((go) => waiting.push(go));
    if (!saves.refuse) {
      await route.continue();
      return;
    }
    const body = route.request().postDataJSON() as Record<string, unknown>;
    const response = await route.fetch({
      postData: {
        ...body,
        card_id: `hylla.work@main/card/not-on-the-board-${info.testId}`,
        base: undefined,
      },
      maxRetries: 0,
    });
    await route.fulfill({ response });
    saves.refused += 1;
  });
  return saves;
}

/**
 * Opens the card, framed as the phone frames it, and its pinned box: the
 * comment box, or the reply box where the card asks an open question.
 */
async function openPinnedForm(
  page: Page,
  nodeId: string,
  work: string,
  formId: "kanban-comment-form" | "kanban-answer-form" = "kanban-comment-form",
): Promise<Locator> {
  await page.goto(`/kanban.html?dir=${encodeURIComponent(work)}`);
  const opener = page.locator(`[data-board-card-id="${nodeId}"]`);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  await mountPhoneHandling(page);
  const detail = page.getByTestId("kanban-card-detail");
  await openPinnedBox(detail);
  return detail.getByTestId(formId);
}

/** Two frames for the composer's measured fit to land, then its motion. */
async function settle(page: Page): Promise<void> {
  await page.evaluate(
    () =>
      new Promise<void>((done) =>
        requestAnimationFrame(() => requestAnimationFrame(() => done())),
      ),
  );
  await transitionsDone(page);
}

/**
 * How far the pinned box's area, the one the composer scrolls (its form's
 * parent), is short of what it holds, px; 0 where it all fits.
 */
async function areaShortBy(form: Locator): Promise<number> {
  return form.evaluate((f) => {
    const area = f.parentElement;
    return area === null ? 0 : area.scrollHeight - area.clientHeight;
  });
}

/**
 * Where the pinned box's typed line stands in the area the composer scrolls,
 * as `revealTyping` keeps it: `lineTop` and `lineBottom` bound the box's last
 * line, the one typed in; `bottom` is the area's visible foot (over the
 * keyboard or the tab bar), `heldBottom` the foot of what is held over
 * the area's top, and `sendBottom` the foot of Send's row under the box. All
 * in viewport px.
 */
async function typedLine(box: Locator): Promise<{
  lineTop: number;
  lineBottom: number;
  bottom: number;
  heldBottom: number;
  sendBottom: number;
}> {
  return box.evaluate((b) => {
    const form = b.closest("form");
    const area = form?.parentElement;
    if (!(area instanceof HTMLElement))
      throw new Error("the pinned box has no area");
    const a = area.getBoundingClientRect();
    let bottom = a.top + area.clientTop + area.clientHeight;
    const vv = window.visualViewport;
    bottom = Math.min(bottom, vv ? vv.offsetTop + vv.height : innerHeight);
    const bar = document.querySelector<HTMLElement>("[data-phone-tab-bar]");
    if (bar !== null && bar.offsetHeight > 0)
      bottom = Math.min(bottom, bar.getBoundingClientRect().top);
    const r = b.getBoundingClientRect();
    const style = getComputedStyle(b);
    const lineBottom =
      r.bottom -
      (Number.parseFloat(style.borderBottomWidth) || 0) -
      (Number.parseFloat(style.paddingBottom) || 0);
    // A `normal` line height has no number: the font's own size, as most
    // fonts set `normal`, stands in, so the line is never zero tall.
    const lineHeight =
      Number.parseFloat(style.lineHeight) ||
      (Number.parseFloat(style.fontSize) || 16) * 1.2;
    const lineTop = lineBottom - lineHeight;
    let heldBottom = a.top + area.clientTop;
    for (const h of form?.querySelectorAll<HTMLElement>(
      "[data-composer-held]",
    ) ?? [])
      if (h.offsetHeight > 0)
        heldBottom = Math.max(heldBottom, h.getBoundingClientRect().bottom);
    const row = form?.querySelector<HTMLElement>("[data-composer-send-row]");
    if (row == null) throw new Error("the pinned box has no Send row");
    const sendBottom = row.getBoundingClientRect().bottom;
    return { lineTop, lineBottom, bottom, heldBottom, sendBottom };
  });
}

/** The top of `alert` on screen, viewport px. */
function topOf(alert: Locator): Promise<number> {
  return alert.evaluate((el) => el.getBoundingClientRect().top);
}

/** The tallest stand-in keyboard an iPhone 17's 874px screen takes. */
const KEYBOARD_MOST_PX = 874 - 130;

/** How short the pinned box's area is with the keyboard `keyboard` px up. */
async function shortAt(
  page: Page,
  form: Locator,
  keyboard: number,
): Promise<number> {
  await showKeyboard(page, keyboard);
  await settle(page);
  return areaShortBy(form);
}

/**
 * Raises the stand-in keyboard, up `from` px, until the pinned box's
 * area is as short of what it holds as the phone's was, a refusal showing;
 * returns the keyboard's height. Measured with the refusal's own words, since
 * how many lines they wrap to sets how much room they need.
 *
 * Where the area's shortfall jumps past the phone's within one pixel of
 * keyboard, as the refusal's own fit or the thread gives way in a step, no
 * keyboard lands on it. Given `steps`, the refusal shown, the first step is
 * taken instead: at least the phone's shortfall, so the box and Send kept at
 * the area's foot still push the refusal's top under what is held unless
 * the composer reveals it, and no taller than the refusal, so some of it
 * stays in sight, as on the phone. Without `steps`, a step fails loud.
 */
async function shortAsThePhone(
  page: Page,
  form: Locator,
  from: number,
  steps?: Locator,
): Promise<number> {
  let keyboard = from;
  let short = 0;
  for (let step = 0; step < 40; step++) {
    await settle(page);
    short = await areaShortBy(form);
    if (Math.abs(short - PHONE_SHORT_PX) <= 1) break;
    keyboard = Math.min(
      KEYBOARD_MOST_PX,
      short > 0 ? keyboard + PHONE_SHORT_PX - short : keyboard + 24,
    );
    await showKeyboard(page, keyboard);
  }
  if (Math.abs(short - PHONE_SHORT_PX) <= 1) return keyboard;

  // The steps above swing back and forth over a jump in the shortfall. The
  // least keyboard leaving the area at least the phone's shortfall is found
  // to the pixel, and the shortfall a pixel below it said, so a step shows
  // as one in the failure.
  const enough = PHONE_SHORT_PX - 1;
  let below = 0;
  let above = KEYBOARD_MOST_PX;
  if ((await shortAt(page, form, above)) >= enough)
    while (above - below > 1) {
      const mid = Math.floor((below + above) / 2);
      if ((await shortAt(page, form, mid)) >= enough) above = mid;
      else below = mid;
    }
  const under = below > 0 ? await shortAt(page, form, below) : 0;
  keyboard = above;
  short = await shortAt(page, form, keyboard);
  const said = `the area is ${short}px short of the refusal at a ${keyboard}px keyboard, ${under}px at ${below}px`;
  if (steps === undefined) {
    expect(Math.abs(short - PHONE_SHORT_PX), said).toBeLessThanOrEqual(1);
    return keyboard;
  }
  const tall = await steps.evaluate((el) => el.getBoundingClientRect().height);
  expect(short, said).toBeGreaterThanOrEqual(enough);
  const most = `${said}; the refusal is ${tall}px tall`;
  expect(short, most).toBeLessThanOrEqual(tall);
  return keyboard;
}

/**
 * Has the devserver refuse each comment sent: the comment goes to a card that
 * is not on the board, and the board's own refusal comes back. `refused`
 * counts the refusals answered.
 */
async function refuseComments(
  page: Page,
  info: TestInfo,
): Promise<{ refused: number }> {
  const sends = { refused: 0 };
  await page.route(backendRoute("/card_comment"), async (route) => {
    const body = route.request().postDataJSON() as Record<string, unknown>;
    const response = await route.fetch({
      postData: {
        ...body,
        card_id: `hylla.work@main/card/not-on-the-board-${info.testId}`,
      },
      maxRetries: 0,
    });
    await route.fulfill({ response });
    sends.refused += 1;
  });
  return sends;
}

/**
 * Each point on the alert's top edge is the alert's own: nothing held over
 * the box, as who it goes to, is drawn on it. The alert is under what is
 * held, and wholly on screen.
 *
 * Where the area cannot hold the whole alert, the box and Send, the words
 * are capped (`fitPinned`): they scroll inside an edge drawn round them
 * (`CAPPED_EDGE`), and that edge is what must show whole, its words from
 * their start. The alert inside it is clipped by design there.
 */
async function expectWholeEdge(alert: Locator): Promise<void> {
  const cappedEdge = alert.locator(
    "xpath=ancestor::*[@data-composer-said-edge][1]",
  );
  const capped = await alert.evaluate((el) => {
    const edge = el.closest<HTMLElement>("[data-composer-said-edge]");
    return edge !== null && getComputedStyle(edge).display !== "contents";
  });
  const judged = capped ? cappedEdge : alert;
  const edge = await judged.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const top =
      r.top + (Number.parseFloat(getComputedStyle(el).borderTopWidth) || 1) / 2;
    const covers = [r.left + 12, r.left + r.width / 2, r.right - 12].map(
      (x) => {
        const hit = document.elementFromPoint(x, top);
        return hit !== null && (el === hit || el.contains(hit))
          ? null
          : (hit
              ?.closest(
                "[data-composer-held], [data-composer-to-summary], [data-composer-to]",
              )
              ?.outerHTML.slice(0, 120) ??
              hit?.outerHTML.slice(0, 120) ??
              "nothing");
      },
    );
    const area = el.closest("form")?.parentElement;
    const held = [
      ...(el
        .closest("form")
        ?.querySelectorAll<HTMLElement>("[data-composer-held]") ?? []),
    ].map((h) => h.getBoundingClientRect().bottom);
    return {
      top: r.top,
      height: r.height,
      heldBottom: held.length > 0 ? Math.max(...held) : null,
      areaScrollTop: area instanceof HTMLElement ? area.scrollTop : null,
      wordsScrollTop:
        el.querySelector<HTMLElement>("[data-composer-alerts]")?.scrollTop ??
        null,
      focused: document.activeElement?.tagName ?? null,
      covers: covers.filter((c) => c !== null),
    };
  });
  const at = JSON.stringify({ capped, ...edge });
  expect(edge.covers, at).toEqual([]);
  if (edge.heldBottom !== null)
    expect(edge.top, at).toBeGreaterThanOrEqual(edge.heldBottom);
  if (capped) expect(edge.wordsScrollTop, at).toBe(0);
  await expect(judged, at).toBeInViewport({ ratio: 1 });
}

test.describe("the composer on a phone (live devserver)", () => {
  for (const colorScheme of ["light", "dark"] as const) {
    test(`Create card has a drawn keyboard focus ring inside its scroll body (${colorScheme})`, async ({
      page,
    }, info) => {
      await page.emulateMedia({ colorScheme });
      await page.addInitScript((mode) => {
        localStorage.setItem("hylla-ui-theme-shadow", mode);
      }, colorScheme);
      const { work } = repo(info);
      await page.goto(`/kanban.html?dir=${encodeURIComponent(work)}`);
      await expect(page.locator("html")).toHaveClass(
        new RegExp(`\\b${colorScheme}\\b`),
      );
      await expect(page.locator("html")).toHaveCSS("color-scheme", colorScheme);
      await page.getByTestId("kanban-new-card-open").click();
      const form = page.getByTestId("kanban-new-card-form");
      await form
        .getByRole("textbox", { name: "Title" })
        .fill("Keyboard focus proof");
      await form.getByRole("textbox", { name: "Details" }).click();
      await snapshotRest(page);
      const create = form.getByRole("button", {
        name: "Create card",
        exact: true,
      });
      const stops = await page
        .locator("button, input, textarea, select, a[href], [tabindex]")
        .count();
      for (let i = 0; i < stops; i += 1) {
        await page.keyboard.press("Tab");
        if (await create.evaluate((el) => document.activeElement === el)) break;
      }
      await expect(create).toBeFocused();
      await expect
        .poll(() =>
          create.evaluate((el) => {
            const body = el.closest("[data-new-card-body]");
            if (!body) throw new Error("Create card has no scroll body");
            const r = el.getBoundingClientRect(),
              b = body.getBoundingClientRect();
            return {
              pageFocused: document.hasFocus(),
              focusVisible: el.matches(":focus-visible"),
              contained:
                r.top >= b.top &&
                r.bottom <= b.bottom &&
                r.left >= b.left &&
                r.right <= b.right,
            };
          }),
        )
        .toEqual({ pageFocused: true, focusVisible: true, contained: true });
      await expect
        .poll(async () => {
          const state = await focusState(page);
          return (
            state !== null && state.focusVisible && hasVisibleIndicator(state)
          );
        })
        .toBe(true);
      await picture(page, info, `create-card-keyboard-focus-${colorScheme}`);
    });
  }

  test("a new card's form stays usable with the keyboard up, with no gap under it", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const { work } = repo(info);
    await page.addInitScript(fakeKeyboard);
    await page.goto(`/kanban.html?dir=${encodeURIComponent(work)}`);
    await page.getByTestId("kanban-new-card-open").click();
    await mountPhoneHandling(page);
    const panel = page.getByTestId("kanban-new-card");
    const form = panel.getByTestId("kanban-new-card-form");
    const title = form.getByRole("textbox", { name: "Title" });
    await title.focus();
    await showKeyboard(page, KEYBOARD_PX);
    await title.fill("Typed with the keyboard up");
    await picture(page, info, "new-card-keyboard-title");

    // The panel runs down to the keyboard: nothing slid the page and left
    // an empty band between the form and the keyboard.
    const gap = await page.evaluate(() => {
      const p = document.querySelector('[data-testid="kanban-new-card"]');
      const vv = window.visualViewport;
      const keyboardTop = vv ? vv.offsetTop + vv.height : window.innerHeight;
      return keyboardTop - (p?.getBoundingClientRect().bottom ?? 0);
    });
    expect(gap).toBeLessThanOrEqual(1);
    expect(await aboveKeyboard(page, "kanban-new-card-form", "input")).toBe(
      true,
    );

    // Each of the rest is one scroll of the form away, and then on screen.
    for (const [name, locate] of [
      ["Details", form.getByRole("textbox", { name: "Details" })],
      ["Add file", form.getByRole("button", { name: "Add file" })],
      ["Create card", form.getByRole("button", { name: "Create card" })],
    ] as const) {
      await locate.scrollIntoViewIfNeeded();
      await expect(locate, name).toBeInViewport({ ratio: 1 });
      const covered = await locate.evaluate((el) => {
        const r = el.getBoundingClientRect();
        const vv = window.visualViewport;
        return r.bottom > (vv ? vv.offsetTop + vv.height : innerHeight) + 0.5;
      });
      expect(covered, `${name} under the keyboard`).toBe(false);
    }
    await form
      .getByRole("textbox", { name: "Details" })
      .fill("Details typed with the keyboard up.");
    await picture(page, info, "new-card-keyboard-details");
    await form
      .getByRole("button", { name: "Create card" })
      .scrollIntoViewIfNeeded();
    await picture(page, info, "new-card-keyboard-create");
  });

  test("with no project open the + says why and asks for a project before anything is picked", async ({
    page,
  }, info) => {
    phoneOnly(info);
    await page.goto("/kanban.html");
    await page.getByTestId("kanban-new-card-open").click();
    const form = page.getByTestId("kanban-new-card-form");
    const plus = form.getByTestId("add-files-button");
    const why = form.getByTestId("add-files-place");
    await expect(why).toHaveText(
      "No project is open. Choose one to add files.",
    );
    await expect(why).toBeVisible();
    await picture(page, info, "no-project-plus");
    await plus.click();
    await expect(page.getByTestId("project-picker")).toBeVisible();
    await picture(page, info, "no-project-picker");
  });

  test("a refused file is said above the pinned box, and the + keeps its place", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const { work } = repo(info);
    const nodeId = mint(info);
    await page.addInitScript(fakeKeyboard);
    await page.goto(`/kanban.html?dir=${encodeURIComponent(work)}`);
    const opener = page.locator(`[data-board-card-id="${nodeId}"]`);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    await mountPhoneHandling(page);
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox", { name: "Comment" });
    await box.focus();
    await showKeyboard(page, KEYBOARD_PX);
    const plus = form.getByTestId("add-files-button");
    const before = await plus.boundingBox();
    await expect(form.getByTestId("add-files-place")).toHaveText(/Saves to/);
    await form.getByTestId("add-files-input").setInputFiles({
      name: ".hidden",
      mimeType: "text/plain",
      buffer: Buffer.from("x"),
    });
    const alert = form.getByRole("alert");
    await expect(alert).toContainText("a name starting with a dot");
    await picture(page, info, "refused-above-box");
    await expect(alert).toBeInViewport({ ratio: 1 });
    const a = await alert.boundingBox();
    const b = await box.boundingBox();
    expect((a?.y ?? 0) + (a?.height ?? 0)).toBeLessThanOrEqual(b?.y ?? 0);
    // The + did not move off Send's line.
    const after = await plus.boundingBox();
    expect(after?.y).toBeCloseTo(before?.y ?? -1, 0);
    await expect(plus).toBeInViewport({ ratio: 1 });
    await alert.getByRole("button", { name: "Dismiss this error" }).click();
    await expect(alert).toHaveCount(0);
    // Dismissing it leaves the typing where it was, keyboard and all.
    await expect(box).toBeFocused();
    await picture(page, info, "after-dismiss");
  });

  test("on an iPhone 17 Pro with the keyboard up, six lines and a file in the box leave the thread its floor", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const { work } = repo(info);
    const nodeId = mint(info);
    await page.setViewportSize({ width: 402, height: 874 });
    await page.addInitScript(fakeKeyboard);
    await page.goto(`/kanban.html?dir=${encodeURIComponent(work)}`);
    const opener = page.locator(`[data-board-card-id="${nodeId}"]`);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    await mountPhoneHandling(page);
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox", { name: "Comment" });
    await box.focus();
    await showKeyboard(page, 405);
    await form.getByTestId("add-files-input").setInputFiles({
      name: "shot.png",
      mimeType: "image/png",
      buffer: Buffer.from(
        "89504e470d0a1a0a0000000d4948445200000001000000010806000000" +
          "1f15c4890000000d49444154789c6360f8cfc0f01f0005000201e2b7e3" +
          "a10000000049454e44ae426082",
        "hex",
      ),
    });
    await expect(
      form.getByRole("list", { name: "Files sent with your comment" }),
    ).toContainText("shot.png");
    await box.fill(
      Array.from({ length: 8 }, (_, i) => `Line ${i + 1}`).join("\n"),
    );
    const sizes = await page.evaluate(() => {
      const panel = document.querySelector(
        '[data-testid="kanban-card-detail"]',
      );
      const body = panel?.querySelector('[data-testid="kanban-card-body"]');
      return {
        panel: panel?.getBoundingClientRect().height ?? 0,
        thread: body?.getBoundingClientRect().height ?? 0,
        rem: Number.parseFloat(
          getComputedStyle(document.documentElement).fontSize,
        ),
      };
    });
    // Four lines, or a quarter of the card where that is less.
    expect(sizes.thread).toBeGreaterThanOrEqual(
      Math.min(6 * sizes.rem, sizes.panel / 4) - 1,
    );
    await expect(
      form.getByRole("button", { name: "Send comment" }),
    ).toBeInViewport({
      ratio: 1,
    });
    await picture(page, info, "tall-box-thread-floor");
  });

  // Card draft-refusal-reason-plain-words-2026-11-06: on an iPhone 17 the
  // alert's top edge went under the held "To" line.
  test("on an iPhone 17, a refused draft's alert shows its whole edge, clear of who it goes to", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const { work } = repo(info);
    const nodeId = mint(info);
    await page.setViewportSize({ width: 402, height: 874 });
    await page.addInitScript(fakeKeyboard);
    await refuseDraftSaves(page, info);
    const form = await openPinnedForm(page, nodeId, work);
    const box = form.getByRole("textbox", { name: "Comment" });
    await box.focus();
    await box.fill("Words the board refuses");
    const alert = form.getByTestId("draft-refused");
    await expect(alert).toBeVisible({ timeout: 10_000 });
    await settle(page);
    await picture(page, info, "draft-refused-edge-0");
    await expectWholeEdge(alert);
  });

  // As the phone had it: the keyboard up, the box's area a little short of
  // the refusal, the box and Send under it, and the refusal arriving while
  // the person types, since a draft is saved in each pause in the typing.
  test("on an iPhone 17 with the keyboard up, a refused draft's alert shows its whole edge, clear of who it goes to", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const { work } = repo(info);
    const nodeId = mint(info);
    await page.setViewportSize({ width: 402, height: 874 });
    await page.addInitScript(fakeKeyboard);
    const saves = await refuseDraftSaves(page, info);
    const form = await openPinnedForm(page, nodeId, work);
    const box = form.getByRole("textbox", { name: "Comment" });
    const alert = form.getByTestId("draft-refused");
    await box.focus();

    // The keyboard is raised until the area is as short of the refusal as
    // the phone's was.
    await showKeyboard(page, 200);
    await box.pressSequentially("Phone run card", { delay: 40 });
    await expect(alert).toBeVisible({ timeout: 10_000 });
    let keyboard = await shortAsThePhone(page, form, 200);

    // The board takes the next save, so the refusal goes, with the
    // keyboard where it is and the box still typed in.
    saves.refuse = false;
    await box.pressSequentially(" words", { delay: 40 });
    await expect(alert).toHaveCount(0, { timeout: 10_000 });
    await expect(box).toBeFocused();

    // Refused again in a pause in the typing, and typed on over it.
    saves.refuse = true;
    await box.pressSequentially(" the board", { delay: 40 });
    await expect(alert).toBeVisible({ timeout: 10_000 });
    await expect(box).toBeFocused();
    const before = saves.refused;
    await box.pressSequentially(" refuses", { delay: 120 });
    // The save after the last key is refused too, as the phone's was.
    await expect
      .poll(() => saves.refused, { timeout: 10_000 })
      .toBeGreaterThan(before);
    await expect(box).toBeFocused();
    await expect(box).toHaveValue("Phone run card words the board refuses");
    // The count is of the route's answers, not of the app taking them in:
    // the alert is judged until the app has shown the refusal just come.
    await expect(async () => {
      await settle(page);
      await expectWholeEdge(alert);
    }).toPass({ timeout: 10_000 });
    await picture(page, info, `draft-refused-edge-${keyboard}`);

    // The next key proves something only where the refusal, shown whole,
    // leaves the typed line under the area's foot. So the keyboard goes up
    // until the refusal's top down to the typed line's foot is taller than
    // the room under what is held. Both are the area's own layout, the same
    // however it is scrolled.
    const room = async () => {
      const line = await typedLine(box);
      return {
        ...line,
        span: line.lineBottom - (await topOf(alert)),
        under: line.bottom - line.heldBottom,
        withSend: line.sendBottom - line.lineTop,
      };
    };
    let fit = await room();
    for (let step = 0; step < 40 && fit.span <= fit.under + 4; step++) {
      if (keyboard >= 874 - 130) break;
      keyboard = Math.min(874 - 130, keyboard + 16);
      await showKeyboard(page, keyboard);
      await settle(page);
      fit = await room();
    }
    expect(
      fit.span,
      `the refusal and the typed line fit under what is held at a ${keyboard}px keyboard: ${JSON.stringify(fit)}`,
    ).toBeGreaterThan(fit.under + 4);
    // The typed line and Send's row under it fit under what is held, so the
    // next key can show both: the browser's own caret scroll shows only the
    // line, Send left under the area's foot.
    expect(
      fit.withSend,
      `the typed line and Send fit under what is held at a ${keyboard}px keyboard: ${JSON.stringify(fit)}`,
    ).toBeLessThanOrEqual(fit.under + 0.5);

    // The refusal goes, and comes again with no key after it: the one input
    // the inserted words make is followed by the save the board refuses.
    saves.refuse = false;
    await box.pressSequentially(" now", { delay: 40 });
    await expect(alert).toHaveCount(0, { timeout: 10_000 });
    saves.refuse = true;
    const again = saves.refused;
    await page.keyboard.insertText(" again");
    await expect
      .poll(() => saves.refused, { timeout: 10_000 })
      .toBeGreaterThan(again);
    await expect(alert).toBeVisible({ timeout: 10_000 });
    await expect(box).toBeFocused();
    const typed = await box.inputValue();
    // Just come, the refusal holds the area: its top clear of what is held,
    // the typed line under the area's foot. Never true, the key below would
    // have nothing to give back.
    await expect(async () => {
      await settle(page);
      const line = await typedLine(box);
      const top = await topOf(alert);
      const at = JSON.stringify({ ...line, alertTop: top });
      expect(top, at).toBeGreaterThanOrEqual(line.heldBottom - 0.5);
      expect(line.lineBottom, at).toBeGreaterThan(line.bottom + 0.5);
    }).toPass({ timeout: 10_000 });
    await picture(page, info, `draft-refused-line-out-${keyboard}`);

    // The next key gives the typed line back, and Send under it, the refusal
    // still shown. Its save is held unanswered, so no new refusal takes the
    // area again. Send in sight is the composer's own doing: the browser's
    // caret scroll brings back the line alone.
    saves.hold = true;
    const refusedBefore = saves.refused;
    await box.press("s");
    await expect(box).toHaveValue(`${typed}s`);
    await expect(async () => {
      await settle(page);
      const line = await typedLine(box);
      expect(line.lineBottom, JSON.stringify(line)).toBeLessThanOrEqual(
        line.bottom + 0.5,
      );
      expect(line.lineTop, JSON.stringify(line)).toBeGreaterThanOrEqual(
        line.heldBottom - 0.5,
      );
      expect(line.sendBottom, JSON.stringify(line)).toBeLessThanOrEqual(
        line.bottom + 0.5,
      );
    }).toPass({ timeout: 10_000 });
    await expect(alert).toBeVisible();
    expect(saves.refused).toBe(refusedBefore);
    await expect(box).toBeFocused();
    await picture(page, info, `draft-refused-typed-on-${keyboard}`);
    saves.release();
  });

  // The reply box is the other pinned box: a refusal arriving there while
  // it is typed in shows whole too, and focus stays in the box.
  test("on an iPhone 17 with the keyboard up, a refused reply draft's alert shows its whole edge, the reply box keeping focus", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const { work } = repo(info);
    const nodeId = mint(info, true);
    await page.setViewportSize({ width: 402, height: 874 });
    await page.addInitScript(fakeKeyboard);
    const saves = await refuseDraftSaves(page, info);
    const form = await openPinnedForm(page, nodeId, work, "kanban-answer-form");
    const box = form.getByRole("textbox", { name: `Your reply to: ${ASKED}` });
    const alert = form.getByTestId("draft-refused");
    await box.focus();
    await showKeyboard(page, 200);
    await box.pressSequentially("Reply the board", { delay: 40 });
    await expect(alert).toBeVisible({ timeout: 10_000 });
    const keyboard = await shortAsThePhone(page, form, 200);

    // The refusal goes, and comes again with no key after it.
    saves.refuse = false;
    await box.pressSequentially(" takes", { delay: 40 });
    await expect(alert).toHaveCount(0, { timeout: 10_000 });
    saves.refuse = true;
    const before = saves.refused;
    await page.keyboard.insertText(" then refuses");
    await expect
      .poll(() => saves.refused, { timeout: 10_000 })
      .toBeGreaterThan(before);
    await expect(alert).toBeVisible({ timeout: 10_000 });
    await expect(box).toBeFocused();

    // Refused again in a pause in the typing, and typed on over it: the
    // refusal stays shown throughout, so only the count of refusals says a
    // new one has come, and the reply box must pass that count on.
    const again = saves.refused;
    await box.pressSequentially(" again", { delay: 120 });
    await expect
      .poll(() => saves.refused, { timeout: 10_000 })
      .toBeGreaterThan(again);
    await expect(box).toBeFocused();
    await expect(box).toHaveValue("Reply the board takes then refuses again");
    // The count is of the route's answers, not of the app taking them in:
    // the alert is judged until the app has shown the refusal just come.
    await expect(async () => {
      await settle(page);
      await expectWholeEdge(alert);
    }).toPass({ timeout: 10_000 });
    await expect(box).toBeFocused();
    await picture(page, info, `reply-draft-refused-edge-${keyboard}`);
  });

  // A send that fails is said in the same place as a refused draft, and
  // arrives as the person waits in the box, Ctrl+Enter having sent it.
  test("on an iPhone 17 with the keyboard up, a refused comment send shows its whole edge, the box keeping focus", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const { work } = repo(info);
    const nodeId = mint(info);
    await page.setViewportSize({ width: 402, height: 874 });
    await page.addInitScript(fakeKeyboard);
    const sends = await refuseComments(page, info);
    const form = await openPinnedForm(page, nodeId, work);
    const box = form.getByRole("textbox", { name: "Comment" });
    const alert = form
      .locator('[data-tone="error"]')
      .filter({ hasText: /Comment not saved|No reply yet/ });
    await box.focus();
    await showKeyboard(page, 200);
    await box.pressSequentially("Words the board refuses", { delay: 40 });
    await box.press("Control+Enter");
    await expect(alert).toBeVisible({ timeout: 10_000 });
    // A failed send's refusal can give way in a step past the phone's
    // shortfall; the first step is taken then (`shortAsThePhone`). Past it
    // the area holds the alert, the box and Send no more, so the words are
    // capped and their edge is judged whole (`expectWholeEdge`).
    const keyboard = await shortAsThePhone(page, form, 200, alert);

    // Dismissed, the press keeping focus in the box; typed on, sent again.
    await form.getByRole("button", { name: "Dismiss this error" }).click();
    await expect(alert).toHaveCount(0);
    await expect(box).toBeFocused();
    await page.keyboard.insertText(" again");
    const before = sends.refused;
    await box.press("Control+Enter");
    await expect
      .poll(() => sends.refused, { timeout: 10_000 })
      .toBeGreaterThan(before);
    await expect(async () => {
      await settle(page);
      await expectWholeEdge(alert);
    }).toPass({ timeout: 10_000 });
    await expect(box).toBeFocused();
    await expect(box).toHaveValue("Words the board refuses again");
    await picture(page, info, `comment-send-refused-edge-${keyboard}`);
  });

  test("a long author name never runs under a comment's or question's controls, down to 320 wide", async ({
    page,
  }, info) => {
    phoneOnly(info);
    // One word with nowhere to break, as an agent's id often is.
    const LONG = "e2elongagentnamewithnowheretobreak";
    const key = `e2e-entry-head-${info.project.name}-${info.retry}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `Long author ${info.project.name}`,
      body: "A card whose thread has a long author.",
    }) as { node_id: string };
    workWrite("hylla_question_ask", {
      card_id: key,
      author: LONG,
      title: "Which **layout** reads best?",
      body: "Asked under a long name.",
    });
    await page.goto("/kanban.html");
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    // Written while the card is open, so it also carries the New mark.
    workWrites(
      [
        [
          "hylla_card_comment",
          { card_id: key, agent_id: LONG, body: "Built it. **Ready** now." },
        ],
      ],
      { cardKey: key, agentId: LONG },
    );
    const comment = detail.locator("[data-entry-new]");
    await expect(comment).toContainText(LONG, { timeout: 30_000 });
    await expect(comment).toContainText("New");
    await expect(
      comment.getByRole("group", { name: `Show comment by ${LONG} as` }),
    ).toBeVisible();
    const question = detail.locator("[data-question-id]");
    for (const width of [375, 320]) {
      await page.setViewportSize({ width, height: 667 });
      await transitionsDone(page);
      expect(
        await comment.evaluate(entryHeadClashes),
        `comment at ${width}`,
      ).toEqual([]);
      expect(
        await question.evaluate(entryHeadClashes),
        `question at ${width}`,
      ).toEqual([]);
      await comment.scrollIntoViewIfNeeded();
      await picture(page, info, `long-author-${width}`);
    }
  });

  test("Details and each comment fold with the one arrow, and only Markdown offers Rendered and Raw", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const nodeId = mint(info);
    await page.goto("/kanban.html");
    const opener = page.locator(`[data-board-card-id="${nodeId}"]`);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail.locator("details, summary")).toHaveCount(0);

    const details = detail.getByRole("button", { name: "Show details" });
    await expect(details).toHaveAttribute("aria-expanded", "false");
    await expect(
      detail.getByText("The card's own words, folded until asked for."),
    ).toBeHidden();
    await details.click();
    await expect(
      detail.getByText("The card's own words, folded until asked for."),
    ).toBeVisible();
    await expect(
      detail.getByRole("button", { name: "Hide details" }),
    ).toHaveAttribute("aria-expanded", "true");

    const plain = detail
      .locator("[data-entry-id]")
      .filter({ hasText: "Plain words only." });
    // Not the last comment, so it opens folded to its line (DL-613).
    await expect(plain.getByText("Plain words only.")).toBeHidden();
    // On its arrow, as a finger presses it: the line's middle is Respond.
    await pressOn(
      page,
      plain
        .getByRole("button", { name: "Show comment by e2e-builder" })
        .locator("xpath=..")
        .locator("[data-fold-arrow]"),
    );
    await expect(plain.getByText("Plain words only.")).toBeVisible();
    await expect(plain.getByRole("group", { name: /as$/ })).toHaveCount(0);
    const marked = detail
      .locator("[data-entry-id]")
      .filter({ hasText: "e2e-reviewer" });
    await expect(
      marked.getByRole("group", { name: "Show comment by e2e-reviewer as" }),
    ).toBeVisible();
    await picture(page, info, "folds-open");
    // Every bar on the card keeps its ring off its words, and nothing it
    // sits in cuts the ring off, at a phone's width too.
    expect(await page.evaluate(foldBarFaults)).toEqual([]);

    const fold = plain.getByRole("button", {
      name: "Hide comment by e2e-builder",
    });
    // At the right edge of the comment.
    const f = await fold.boundingBox();
    const c = await plain.boundingBox();
    expect(
      (c?.x ?? 0) + (c?.width ?? 0) - ((f?.x ?? 0) + (f?.width ?? 0)),
    ).toBeLessThan(12);
    // On its arrow, as a finger presses it: the button is the whole line, so
    // its middle can be Respond all, which keeps its own press.
    await pressOn(page, fold.locator("xpath=..").locator("[data-fold-arrow]"));
    await expect(plain.getByText("Plain words only.")).toBeHidden();
    await expect(plain).toContainText("e2e-builder");
    await expect(
      plain.getByRole("button", { name: "Show comment by e2e-builder" }),
    ).toHaveAttribute("aria-expanded", "false");
    await picture(page, info, "comment-folded");

    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withTags(WCAG)
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
  });

  test("a fold opens from its whole bar: its words, the room between, the arrow; a switch on it never folds", async ({
    page,
  }, info) => {
    phoneOnly(info);
    const nodeId = mint(info);
    await page.goto("/kanban.html");
    const opener = page.locator(`[data-board-card-id="${nodeId}"]`);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    const words = detail.getByText(
      "The card's own words, folded until asked for.",
    );
    const press = detail.getByRole("button", { name: /^(Show|Hide) details$/ });
    // The bar is the button's own parent.
    const bar = press.locator("xpath=..");
    await expect(bar).toHaveAttribute("data-fold-bar", "");
    await expect(bar).toHaveCount(1);
    // A finger's size, the whole bar, and the one button the size of it all.
    const box = await bar.boundingBox();
    expect(box?.height ?? 0).toBeGreaterThanOrEqual(44);
    expect(await press.boundingBox()).toEqual(box);

    // Its word.
    const word = bar.getByText("Details", { exact: true });
    await pressOn(page, word);
    await expect(press).toHaveAttribute("aria-expanded", "true");
    await expect(words).toBeVisible();
    await picture(page, info, "details-open-from-word");
    // The room between the word, as its letters are drawn, and the arrow.
    const label = await word.evaluate((el) => {
      const r = document.createRange();
      r.selectNodeContents(el);
      const { x, width } = r.getBoundingClientRect();
      return { x, width };
    });
    const arrow = await bar.locator("[data-fold-arrow]").boundingBox();
    if (box === null || label === null || arrow === null)
      throw new Error("the bar is not drawn");
    const gapX = (label.x + label.width + arrow.x) / 2;
    expect(arrow.x - (label.x + label.width)).toBeGreaterThan(40);
    await page.mouse.click(gapX, box.y + box.height / 2);
    await expect(press).toHaveAttribute("aria-expanded", "false");
    await expect(words).toBeHidden();
    await picture(page, info, "details-closed-from-room");
    // The arrow.
    await pressOn(page, bar.locator("[data-fold-arrow]"));
    await expect(press).toHaveAttribute("aria-expanded", "true");
    // The keyboard, on the bar's one button, ringed round the whole bar.
    await press.focus();
    await page.keyboard.press("Enter");
    await expect(press).toHaveAttribute("aria-expanded", "false");
    await expect(press).not.toHaveCSS("outline-style", "none");
    await page.keyboard.press(" ");
    await expect(press).toHaveAttribute("aria-expanded", "true");

    // A comment folds from its author's name; its Rendered/Raw switch is its
    // own and never folds it.
    const marked = detail
      .locator("[data-entry-id]")
      .filter({ hasText: "e2e-reviewer" });
    const fold = marked.getByRole("button", {
      name: "Hide comment by e2e-reviewer",
    });
    await marked.getByRole("button", { name: "Raw" }).click();
    await expect(fold).toHaveAttribute("aria-expanded", "true");
    await pressOn(page, marked.locator("[data-entry-by]"));
    await expect(
      marked.getByRole("button", { name: "Show comment by e2e-reviewer" }),
    ).toHaveAttribute("aria-expanded", "false");
  });
});
