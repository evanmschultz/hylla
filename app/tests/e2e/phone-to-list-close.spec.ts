import type { Locator, Page, TestInfo } from "@playwright/test";
import { transitionsDone } from "./a11y-ipc";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import {
  addTheBar,
  fakeKeyboard,
  mountPhoneHandling,
  phoneAndTabletOnly,
  showKeyboard,
} from "./fake-keyboard";
import { picture } from "./picture";
import { expect, test } from "./strict-page";
import { workWrite, workWrites } from "./work-writes";

/**
 * How the phone's list of who gets it shuts while a person writes: the rows
 * it sent away stay away, and the thread does not move, until focus is back
 * in the box. The board's card is the live devserver's, and the bar over the
 * keyboard is the app's own (`mount/keyboardBar.tsx`). The keyboard is a
 * stand-in (`fake-keyboard.ts` says what it cannot show).
 */

/** Whether the card's author row and the reply box's To chips take room. */
async function rowsShown(
  detail: Locator,
): Promise<{ madeBy: boolean; to: boolean }> {
  return detail.evaluate((card) => {
    const shown = (el: Element) =>
      el.getClientRects().length > 0 && el.getBoundingClientRect().height > 0;
    return {
      madeBy: [...card.querySelectorAll("[data-card-made-by]")].some(shown),
      to: [
        ...card.querySelectorAll(
          '[data-testid="kanban-comment-form"] [data-composer-to]',
        ),
      ].some(shown),
    };
  });
}

/**
 * What the page saw while a finger was held down outside the list: each
 * frame read with the list gone, inside the press's 1 s rest
 * (`OutsideOnlyShuts`), and every event of the press that reached what is
 * under it.
 */
type Hold = {
  start: number;
  end: number;
  frames: number;
  markLost: number;
  madeByBack: number;
  rowBack: number;
  /** The thread's height and scroll position on each frame. */
  thread: { top: number; tall: number }[];
  reached: string[];
  /** What the thread measured at the press and on each frame, for a failure. */
  seen: string[];
};

/**
 * A finger held down outside the list of who gets it, opened while writing:
 * the list shuts as the finger goes down, and focus goes back to the box only
 * as it lifts, where iOS lets focus raise the keyboard. Until the lift the
 * list's button keeps its mark (`data-list-active`), so the author's row and
 * the To chips stay away and the thread is already where it rests once
 * focus is back: the close is one step, not two. Playwright's
 * `touchscreen.tap` lifts at once, so the held touch is Chromium's CDP.
 */
test.describe("with a finger held down outside the list of who gets it", () => {
  test.use({ hasTouch: true });

  test("card: a finger held outside the list shuts it, the rows stay away and the thread rests where the lift leaves it, then the box has focus", async ({
    page,
  }, info) => {
    await holdOutside(page, info, false);
  });

  test("card: measuring the panel again during the hold leaves the thread still through the lift", async ({
    page,
  }, info) => {
    await holdOutside(page, info, true);
  });

  async function holdOutside(page: Page, info: TestInfo, resize: boolean) {
    phoneAndTabletOnly(info);
    test.skip(
      info.project.name.startsWith("webkit-"),
      "a held touch is made with Chromium's CDP; WebKit's driver has none",
    );
    const shot = resize ? "outside-hold-resized" : "outside-hold";
    const key = `e2e-${shot}-${info.project.name}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "backlog",
      title: "Hold outside the list",
      body: "Minted by phone-keyboard-bar.spec.ts.",
    }) as { node_id: string };
    // Enough thread to scroll above the box, so a row that came back above
    // would move what is read.
    workWrites(
      Array.from(
        { length: 8 },
        (_, n) =>
          [
            "hylla_card_comment",
            {
              card_id: key,
              agent_id: "builder",
              body: `Comment ${n + 1}, long enough to wrap on a phone, so the thread above the box scrolls.`,
            },
          ] as const,
      ),
      { cardKey: key, agentId: "builder" },
    );
    await page.addInitScript(fakeKeyboard);
    await page.goto("/kanban.html", { waitUntil: "load" });
    const opener = await boardTile(page, card.node_id);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    await mountPhoneHandling(page);
    await addTheBar(page);
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox");
    const thread = detail.getByTestId("kanban-card-body");
    const fold = detail.getByRole("button", { name: /^(Hide|Show) comments$/ });
    await expect(fold).toHaveAttribute("aria-expanded", "true");
    await expect(
      detail.locator("[data-card-made-by]"),
      "the card says who made it",
    ).toHaveCount(1);
    await expect(
      form.locator("[data-composer-to]").first(),
      "the box has its row of To chips",
    ).toBeAttached();

    await box.click();
    await page.keyboard.type("Half written");
    // A short phone's keyboard: the card above it is under 24rem tall, where
    // writing gives the author's row to the thread (`phoneInputs.css`).
    const tall = page.viewportSize()?.height ?? 0;
    await showKeyboard(page, tall - 360);
    await expect(box).toBeFocused();
    const who = form.locator(
      '[data-composer-to-summary] [data-testid="composer-to-line"]',
    );
    await expect(who, "who it goes to, on the box's label line").toBeVisible();
    await thread.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await who.click();
    const menu = page.getByRole("menu");
    await expect(menu).toBeVisible();
    await transitionsDone(page);
    await expect(who, "the open list's button is marked").toHaveAttribute(
      "data-list-active",
      "",
    );
    await expect
      .poll(() => rowsShown(detail), {
        message:
          "with the list open, the author's row and the To chips are away",
      })
      .toEqual({ madeBy: false, to: false });

    // A spot clear of the list and its button: the thread's own edge, or
    // the card's bar where the list covers the thread. Then the page records
    // each frame of the hold, and any event of the press that reaches it.
    const at = await detail.evaluate((card, resize) => {
      const form = card.querySelector('[data-testid="kanban-comment-form"]');
      const thread = card.querySelector<HTMLElement>(
        '[data-testid="kanban-card-body"]',
      );
      if (form === null || thread === null) return null;
      const bottom = window.visualViewport?.height ?? window.innerHeight;
      const clear = (x: number, y: number, place: Element): boolean => {
        const hit = document.elementFromPoint(x, y);
        return (
          hit !== null &&
          place.contains(hit) &&
          hit.closest('[role="menu"], [aria-haspopup="menu"]') === null
        );
      };
      let place: Element | null = null;
      let x = 0;
      let y = 0;
      for (const candidate of [
        thread,
        card.querySelector('[data-testid="kanban-card-bar"]'),
      ]) {
        if (candidate === null) continue;
        const r = candidate.getBoundingClientRect();
        for (
          let down = Math.max(r.top, 0) + 4;
          down < Math.min(r.bottom, bottom) - 4;
          down += 8
        ) {
          if (clear(r.left + 8, down, candidate)) {
            place = candidate;
            x = r.left + 8;
            y = down;
            break;
          }
        }
        if (place !== null) break;
      }
      if (place === null) return null;
      const hold: Hold = {
        start: -1,
        end: -1,
        frames: 0,
        markLost: 0,
        madeByBack: 0,
        rowBack: 0,
        thread: [],
        reached: [],
        seen: [],
      };
      // What tells apart why the thread moves: the bar over the keyboard and
      // the room it takes, the box's height and cap, and the To row.
      const barSight = () => {
        const root = document.documentElement;
        const said = getComputedStyle(root);
        const box = form.querySelector<HTMLElement>("textarea");
        const to = form.querySelector<HTMLElement>("[data-composer-to]");
        return `bar ${document.querySelector("[data-keyboard-bar]") !== null}, bar height ${said.getPropertyValue("--keyboard-bar-height").trim() || "-"} (inline ${root.style.getPropertyValue("--keyboard-bar-height") || "-"}), vv height ${said.getPropertyValue("--vv-height").trim() || "-"} (inline ${root.style.getPropertyValue("--vv-height") || "-"}), box ${box?.offsetHeight ?? "-"} max ${box?.style.maxHeight || "-"}, to row ${to?.offsetHeight ?? "-"}`;
      };
      const measure = (when: string) =>
        hold.seen.push(
          `${when}: top ${thread.scrollTop} of ${thread.scrollHeight}, tall ${thread.clientHeight}, card ${card.clientHeight}, form ${form.clientHeight}, writing ${form.hasAttribute("data-composer-writing")}, line ${form.hasAttribute("data-composer-line")}, keyboard ${document.documentElement.getAttribute("data-keyboard")}, focus ${document.activeElement?.tagName}, ${barSight()}`,
        );
      (
        window as unknown as { __holdMeasure: (when: string) => void }
      ).__holdMeasure = measure;
      (window as unknown as { __hold: Hold }).__hold = hold;
      (window as unknown as { __holdThread: HTMLElement }).__holdThread =
        thread;
      for (const kind of [
        "pointerdown",
        "pointerup",
        "mousedown",
        "mouseup",
        "touchend",
        "click",
      ])
        place.addEventListener(kind, () => hold.reached.push(kind));
      const shown = (el: Element) =>
        el.getClientRects().length > 0 && el.getBoundingClientRect().height > 0;
      const frame = () => {
        if (hold.end >= 0) return;
        const rest = performance.now() - hold.start < 1000;
        if (document.querySelector('[role="menu"]') === null && rest) {
          hold.frames += 1;
          const button = form.querySelector(
            '[data-composer-to-summary] [data-testid="composer-to-line"]',
          );
          if (button?.hasAttribute("data-list-active") !== true)
            hold.markLost += 1;
          if ([...card.querySelectorAll("[data-card-made-by]")].some(shown))
            hold.madeByBack += 1;
          if ([...form.querySelectorAll("[data-composer-to]")].some(shown))
            hold.rowBack += 1;
          hold.thread.push({
            top: thread.scrollTop,
            tall: thread.clientHeight,
          });
          measure(`frame ${hold.frames}`);
          // Force a fresh panel measurement before focus returns. A one-pixel
          // change leaves the text on the same lines but used to make the
          // compact box look as if it would fit with its full padding.
          if (resize && hold.frames === 2)
            (card as HTMLElement).style.maxWidth = `${card.clientWidth - 1}px`;
        }
        requestAnimationFrame(frame);
      };
      // Heard on the window, ahead of the list's own listeners on the
      // document: the start comes before the press's rest begins, and the
      // end before the lift gives focus back.
      window.addEventListener(
        "pointerdown",
        () => {
          hold.start = performance.now();
          measure("press");
          requestAnimationFrame(frame);
        },
        { capture: true, once: true },
      );
      const lifted = () => {
        if (hold.end >= 0) return;
        hold.end = performance.now();
        measure("lift");
      };
      window.addEventListener("pointerup", lifted, { capture: true });
      window.addEventListener("touchend", lifted, { capture: true });
      return { x, y };
    }, resize);
    expect(at, "a spot clear of the list to put the finger on").not.toBeNull();
    if (at === null) return;

    const cdp = await page.context().newCDPSession(page);
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchStart",
      touchPoints: [{ x: at.x, y: at.y }],
    });
    // Held until six frames are read with the list gone, inside the rest.
    await page.evaluate(
      () =>
        new Promise<void>((done) => {
          const hold = (window as unknown as { __hold: Hold }).__hold;
          const check = () => {
            if (hold.frames >= 6 || performance.now() - hold.start > 900)
              done();
            else requestAnimationFrame(check);
          };
          check();
        }),
    );
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchEnd",
      touchPoints: [],
    });

    const readHold = () =>
      page.evaluate(() => (window as unknown as { __hold: Hold }).__hold);
    const held = await readHold();
    expect(held.end, "the page heard the finger lift").toBeGreaterThan(
      held.start,
    );
    expect(
      held.end - held.start,
      "the finger lifted inside the press's 1 s rest, where its lift gives focus back",
    ).toBeLessThan(1000);
    expect(
      held.frames,
      "frames read with the finger down and the list shut",
    ).toBeGreaterThanOrEqual(6);
    expect(
      held.markLost,
      "frames where the shut list's button lost its mark, the finger still down",
    ).toBe(0);
    expect(
      held.madeByBack,
      "frames where the card's 'Made by' row came back, the finger still down",
    ).toBe(0);
    expect(
      held.rowBack,
      "frames where the box's To chips came back, the finger still down",
    ).toBe(0);

    await expect(box, "the lift gave focus back to the box").toBeFocused();
    // The close is one step: with the finger down the thread is already
    // where it rests once focus is back, so the lift moves nothing again.
    const rest = await page.evaluate(() => {
      const thread = (window as unknown as { __holdThread: HTMLElement })
        .__holdThread;
      return { top: thread.scrollTop, tall: thread.clientHeight };
    });
    // One more record, two frames after focus came back: a failure then
    // shows where the thread rests beside where it was.
    const seen = await page.evaluate(
      () =>
        new Promise<string[]>((done) =>
          requestAnimationFrame(() =>
            requestAnimationFrame(() => {
              const w = window as unknown as {
                __hold: Hold;
                __holdMeasure: (when: string) => void;
              };
              w.__holdMeasure("rest");
              done(w.__hold.seen);
            }),
          ),
        ),
    );
    expect(
      held.thread.filter(
        (f) =>
          Math.abs(f.top - rest.top) > 1 || Math.abs(f.tall - rest.tall) > 1,
      ).length,
      `frames, the finger still down, where the thread was not yet where it rests after the lift (top ${rest.top}, tall ${rest.tall})\n${seen.join("\n")}`,
    ).toBe(0);
    await expect(
      who,
      "with focus back, the button's mark is gone",
    ).not.toHaveAttribute("data-list-active");
    await expect
      .poll(() => rowsShown(detail), {
        message:
          "focus in the box keeps the author's row and the To chips away",
      })
      .toEqual({ madeBy: false, to: false });
    await expect(box).toHaveValue("Half written");
    await picture(page, info, shot);
    // Read again: the press's click, had it come, comes after the lift.
    expect(
      (await readHold()).reached,
      "the press reached nothing under it",
    ).toEqual([]);
    await expect(fold, "the press folded nothing").toHaveAttribute(
      "aria-expanded",
      "true",
    );
  }
});
