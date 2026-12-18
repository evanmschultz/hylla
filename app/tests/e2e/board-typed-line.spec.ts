import type { Locator, Page, TestInfo } from "@playwright/test";
import { transitionsDone } from "./a11y-ipc";
import { boardTile } from "./board-tile";
import { openCardHeader, openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { pressTab } from "./focus-tab";
import { foldBarFaults } from "./fold-bars";
import { pressOn } from "./press-on";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";
import { threadBesideNewComment, typedLineFaults } from "./typed-line";
import { workWrite, workWrites } from "./work-writes";

/**
 * THE LINE BEING TYPED AND SEND STAY IN SIGHT, for a card opened from the
 * board sidebar at the app's own window sizes, against the live devserver:
 * however many lines are typed into the card's pinned box, with the card's
 * header open, the line with the caret and the Send button are inside the
 * card, inside the pinned area and on top. The sidebar is where the narrow
 * windows put the board, and where the desktop app showed typed text running
 * off the card. Below 768 px the open card leaves the sidebar and takes the
 * window's full width.
 *
 * Window sizes are set by the test, so it runs in the 1280x800 projects only,
 * Chromium and WebKit, the engine the desktop app renders with.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";
const ORCH = "e2e-orchestrator";
const ASKED = "Which way round?";

/** The app's own window sizes. */
const SIZES = [
  [800, 600],
  [480, 700],
  [360, 640],
] as const;

test.skip(
  ({ viewport }) => viewport?.width !== 1280,
  "window sizes are set by the test: the 1280x800 projects run it",
);

/** A short stamp no other project, test or retry shares. */
function stamp(info: TestInfo): string {
  const raw = `${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`;
  let h = 0;
  for (const c of raw) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return `${h.toString(36)}${Date.now().toString(36).slice(-4)}`;
}

/** A board card with two agents' comments, and an open question if asked. */
function mint(info: TestInfo, ask: boolean): string {
  const s = stamp(info);
  const key = `e2e-typed-${s}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `Typed line ${s}`,
    body: "Minted by board-typed-line.spec.ts.",
  }) as { node_id: string };
  for (const [agentId, body] of [
    [`e2e-builder-${s}`, "Built it."],
    [`e2e-reviewer-${s}`, "Reviewed it."],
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
      body: "Say which way round the strip goes.",
    });
  return card.node_id;
}

/** Below this width an open card takes the window's full width (`COMPACT_QUERY`). */
const FULL_WIDTH_CARD_BELOW = 768;

/**
 * The app at `width`x`height`, its board in the Hylla sidebar, a card opened
 * there: in the sidebar, or across the full width below 768 px.
 */
async function openFromSidebar(
  page: Page,
  id: string,
  width: number,
  height: number,
): Promise<Locator> {
  await page.setViewportSize({ width, height });
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
  });
  await page.goto(FIRST_SCREEN);
  const hylla = page.getByRole("complementary", { name: "Hylla" });
  await expect(hylla).toBeVisible();
  const unfold = hylla.getByRole("button", { name: "Show Hylla" });
  if (await unfold.isVisible()) await unfold.click();
  await hylla
    .getByRole("toolbar", { name: "Hylla panels" })
    .getByRole("button", { name: "Board" })
    .click();
  const side = page.locator('aside [data-feature-surface="kanban"]');
  const opener = await boardTile(side, id, { firstRead: 60_000 });
  await expect(opener).toBeAttached({ timeout: 60_000 });
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const home =
    width < FULL_WIDTH_CARD_BELOW
      ? page.locator("main [data-full-width-card]")
      : side;
  const detail = home.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  // These cases write in the box, which the person opens first (DL-605).
  await openPinnedBox(detail);
  return detail;
}

/** What of the line being typed and of Send is out of sight (`typed-line.ts`). */
function typedLineHidden(form: Locator): Promise<string[]> {
  return form.evaluate(typedLineFaults);
}

async function shot(page: Page, info: TestInfo, name: string) {
  await transitionsDone(page);
  const file = info.outputPath(`${name}.png`);
  await page.screenshot({ path: file });
  await info.attach(name, { path: file, contentType: "image/png" });
}

/** Eight lines, one at a time, each judged once it is typed. */
async function typeLines(
  page: Page,
  info: TestInfo,
  form: Locator,
  size: string,
): Promise<void> {
  for (let i = 1; i <= 8; i++) {
    if (i > 1) await page.keyboard.press("Enter");
    await page.keyboard.type(`Line ${i} of what I am writing.`);
    await expect
      .poll(() => typedLineHidden(form), {
        message: `line ${i} at ${size}`,
        timeout: 3_000,
      })
      .toEqual([])
      .catch(async (e) => {
        await shot(page, info, `typed-hidden-${size}-line-${i}`);
        throw e;
      });
  }
}

test.describe("the typed line and Send stay in sight (live devserver)", () => {
  for (const [width, height] of SIZES) {
    const size = `${width}x${height}`;
    test(`typing many lines with the header opened by a press on its title, ${size}`, async ({
      page,
    }, info) => {
      test.setTimeout(120_000);
      const errors = collectBrowserErrors(page);
      const detail = await openFromSidebar(
        page,
        mint(info, false),
        width,
        height,
      );
      await expect(detail).toHaveAttribute("data-card-head", "hidden");
      // Opened by the reader's press on the title: kept open for reading,
      // and the typing still needs its line in sight.
      const title = detail.getByTestId("kanban-card-head-toggle");
      await pressOn(page, title);
      await expect(detail).toHaveAttribute("data-card-head", "shown");
      const form = detail.getByTestId("kanban-comment-form");
      await form.getByRole("textbox").click();
      await typeLines(page, info, form, size);
      await shot(page, info, `typed-${size}`);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });

    test(`typing many lines in a box reached by Tab, the header as the card opened, ${size}`, async ({
      page,
    }, info) => {
      test.setTimeout(120_000);
      const errors = collectBrowserErrors(page);
      const detail = await openFromSidebar(
        page,
        mint(info, false),
        width,
        height,
      );
      await expect(detail).toHaveAttribute("data-card-head", "hidden");
      const form = detail.getByTestId("kanban-comment-form");
      const box = form.getByRole("textbox");
      // By the keys alone: no press marks the move as the person's own.
      // From the card's bar onward: its title, the press after Back.
      await detail.getByTestId("kanban-card-head-toggle").focus();
      let reached = false;
      for (let i = 0; i < 40 && !reached; i++) {
        await pressTab(page);
        reached = await box.evaluate((el) => el === document.activeElement);
      }
      expect(reached, "Tab reaches the comment box").toBe(true);
      await typeLines(page, info, form, `tab-${size}`);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }

  test("the New comment button covers nothing in the thread, 800x600", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const s = stamp(info);
    const key = `e2e-typed-new-${s}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `New comment ${s}`,
      body: "Minted by board-typed-line.spec.ts.",
    }) as { node_id: string };
    // Enough thread that the card scrolls, each comment with its own bar.
    const builder = `e2e-builder-${s}`;
    for (let n = 1; n <= 6; n++)
      workWrites(
        [
          [
            "hylla_card_comment",
            { card_id: key, agent_id: builder, body: `Note ${n}.\n\nMore.` },
          ],
        ],
        { cardKey: key, agentId: builder },
      );
    const detail = await openFromSidebar(page, card.node_id, 800, 600);
    const body = detail.getByTestId("kanban-card-body");
    await expect(detail.locator("[data-entry-id]")).toHaveCount(6, {
      timeout: 30_000,
    });
    await body.evaluate((el) => {
      el.scrollTop = 0;
      el.dispatchEvent(new Event("scroll"));
    });
    workWrites(
      [
        [
          "hylla_card_comment",
          { card_id: key, agent_id: builder, body: "One more thing." },
        ],
      ],
      { cardKey: key, agentId: builder },
    );
    // Exactly: the card's title, "New comment …", is a press of its own.
    const jump = detail.getByRole("button", {
      name: "New comment",
      exact: true,
    });
    await expect(jump).toBeVisible({ timeout: 30_000 });
    // Nothing of the thread shows beside it on its line: what scrolls there
    // is under it whole, as under the card's edge, never cut round a button.
    const showing = () => jump.evaluate(threadBesideNewComment);
    // Wherever the thread is scrolled to under it.
    for (const top of [0, 40, 80, 120]) {
      await body.evaluate((el, to) => {
        el.scrollTop = to;
      }, top);
      if (!(await jump.isVisible())) break;
      expect(await showing(), `scrolled to ${top}`).toEqual([]);
    }
    await shot(page, info, "new-comment-800x600");
    await jump.click();
    await expect(jump).toBeHidden();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a card's reply box, opened on its question, shows the box and Send, 360x640", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const detail = await openFromSidebar(page, mint(info, true), 360, 640);
    const form = detail.getByTestId("kanban-answer-form");
    const box = form.getByRole("textbox", { name: `Your reply to: ${ASKED}` });
    await box.click();
    await expect(box).toBeFocused();
    await expect
      .poll(() => typedLineHidden(form), { timeout: 3_000 })
      .toEqual([])
      .catch(async (e) => {
        await shot(page, info, "reply-opened-hidden-360x640");
        throw e;
      });
    await typeLines(page, info, form, "reply-360x640");
    await shot(page, info, "reply-typed-360x640");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("at rest with the header open, nothing in the empty comment box is cut at the card's foot where the card first runs short", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const detail = await openFromSidebar(page, mint(info, false), 800, 900);
    await openCardHeader(detail);
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox");
    // Nothing in the box has focus: the card is being read.
    await expect(box).not.toBeFocused();
    /**
     * The pinned area's room, and how far down it the box and Send end, Send
     * where it was last drawn: the area's bottom padding may scroll out of
     * sight, and the words beside or under Send.
     */
    const room = () =>
      form.evaluate((f) => {
        const dock = f.closest<HTMLElement>("[data-card-dock]");
        const box = f.querySelector("textarea");
        const send = f.querySelector<HTMLElement>('button[type="submit"]');
        if (dock === null || box === null || send === null)
          return { room: 0, toBox: 0, toSend: null };
        const top = f.getBoundingClientRect().top;
        return {
          room:
            dock.clientHeight -
            Number.parseFloat(getComputedStyle(dock).paddingTop),
          toBox: box.getBoundingClientRect().bottom - top,
          toSend:
            send.offsetHeight > 0
              ? send.getBoundingClientRect().bottom - top
              : null,
        };
      });
    // Shorter and shorter, to the first height where Send would be cut by
    // more than a hair. Below that the box itself runs short, and the header
    // folds as the person moves into it.
    let height = 900;
    let at = await room();
    let toSend = at.toSend ?? 0;
    expect(toSend, "Send drawn at the tallest").toBeGreaterThan(0);
    for (; height >= 400; height -= 5) {
      await page.setViewportSize({ width: 800, height });
      await transitionsDone(page);
      at = await room();
      toSend = at.toSend ?? toSend;
      if (at.room < toSend - 8) break;
    }
    expect(
      at.room,
      `at 800x${height}, room for the box: ${JSON.stringify(at)}`,
    ).toBeGreaterThanOrEqual(at.toBox - 1);
    // Nothing on the box cut at the card's foot: what shows, shows whole.
    const cut = () =>
      form.evaluate((f) => {
        const dock = f.closest("[data-card-dock]")?.getBoundingClientRect();
        if (dock === undefined) return ["no pinned area"];
        return [...f.querySelectorAll<HTMLElement>("button, textarea")]
          .filter((el) => el.offsetHeight > 0)
          .flatMap((el) => {
            const r = el.getBoundingClientRect();
            const inside = r.top >= dock.top - 1 && r.bottom <= dock.bottom + 1;
            return inside
              ? []
              : [
                  `${el.getAttribute("aria-label") ?? el.textContent?.trim() ?? el.tagName} at ${Math.round(r.top)}-${Math.round(r.bottom)} in ${Math.round(dock.top)}-${Math.round(dock.bottom)}`,
                ];
          });
      });
    await expect
      .poll(cut, { timeout: 3_000 })
      .toEqual([])
      .catch(async (e) => {
        await shot(page, info, `rest-cut-800x${height}`);
        throw e;
      });
    // Who it goes to still shows, and can be changed.
    await expect(form.getByTestId("composer-to")).toBeVisible();
    expect(await page.evaluate(foldBarFaults)).toEqual([]);
    await shot(page, info, `rest-800x${height}`);
    // Moving into the box brings Send back, and the line and Send stay in
    // sight as the person writes.
    await box.click();
    await page.keyboard.type("Looks right.");
    await expect.poll(() => typedLineHidden(form)).toEqual([]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
