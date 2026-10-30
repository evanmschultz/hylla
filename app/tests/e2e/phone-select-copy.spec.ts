import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { BACKEND_ADDR, BACKEND_URL } from "./backend";
import { openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { framePhoneShell } from "./fake-keyboard";
import { installTauriShellBridge } from "./tauri-shell-bridge";

/**
 * TEXT ON THE PHONE CAN BE SELECTED AND COPIED: what a person reads is
 * selectable, what a person presses is not, and nothing cancels the touch a
 * long-press starts with. Against the LIVE devserver (HYLLA.md §9).
 *
 * The phone build's own page needs a paired desktop, so this opens the board
 * and the settings page Vite serves and loads the phone entry's stylesheet and
 * listeners on them (`src/mobile/main.tsx`). Each case first reads the page
 * WITHOUT that stylesheet, where the page's own default leaves text
 * unselectable: a check that cannot see that default proves nothing about the
 * phone's answer to it. A card's text is selectable on the desktop too, so the
 * card case sees the default on a bare element of its own.
 *
 * A browser has no long-press, no selection handles and no system Copy menu.
 * Those are seen on the simulator; this is the gate that keeps the page from
 * refusing them.
 *
 * SEED CONTRACT — `fixtures/e2e-seed-board.json` writes one card per viewport
 * size keyed `e2e-long-<device>-<width>x<height>`. This spec only reads it and
 * never answers, so every engine at that size, and a retry, finds it as seeded.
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
  return card;
}

/** Loaded as the phone entry loads them; Vite serves the modules as source. */
async function loadPhoneEntry(page: Page): Promise<void> {
  await page.addScriptTag({
    type: "module",
    content: [
      'import "/src/mobile/phoneInputs.css";',
      'import "/src/mobile/phoneSelect.css";',
      'import { trackVisualViewport } from "/src/mobile/viewport.ts";',
      'import { trackBackSwipe } from "/src/mobile/backSwipe.ts";',
      'import { keepSelectionDrag } from "/src/mobile/selectionDrag.ts";',
      "trackVisualViewport(document.documentElement);",
      "keepSelectionDrag(window);",
      "trackBackSwipe(document, () => {});",
      'document.documentElement.setAttribute("data-phone-entry", "");',
    ].join("\n"),
  });
  await framePhoneShell(page);
  await expect(page.locator("html")).toHaveAttribute("data-phone-entry", "");
}

interface Survey {
  /** Visible text a person reads that the page refuses to select. */
  unselectable: string[];
  /** Visible text outside any control, selectable or not. */
  readable: number;
  /** Visible controls whose label could be selected. */
  selectableControls: string[];
  controls: number;
  /** Visible text fields that refuse selection. */
  deadFields: string[];
  fields: number;
}

/**
 * Every visible text node under `rootSelector`, sorted by whether a person
 * reads it or presses it. Ranges over the page rather than naming elements, so
 * text added later is covered without a new line here.
 */
function survey(page: Page, rootSelector: string): Promise<Survey> {
  return page.evaluate((selector) => {
    // A fold bar is one button the size of the bar (DL-564): its words are
    // that button's label, drawn above it, not text beside it.
    const CONTROL =
      'button, label, summary, select, nav, canvas, [role="button"], [role="tab"], [role="tablist"], [role="menu"], [role="option"], [role="switch"], [role="checkbox"], [role="radio"], [role="slider"], [role="separator"], [draggable="true"], [data-fold-bar], .xterm';
    const FIELD = 'input, textarea, [contenteditable="true"]';
    // `auto` takes the parent's answer, and engines differ on whether the
    // computed value already says so.
    const effective = (el: Element | null): string => {
      for (let at = el; at !== null; at = at.parentElement) {
        const cs = getComputedStyle(at);
        const v =
          cs.getPropertyValue("-webkit-user-select") ||
          cs.getPropertyValue("user-select");
        if (v !== "" && v !== "auto") return v;
      }
      return "text";
    };
    const root = document.querySelector(selector);
    if (root === null) throw new Error(`no ${selector}`);
    const out = {
      unselectable: [] as string[],
      readable: 0,
      selectableControls: [] as string[],
      controls: 0,
      deadFields: [] as string[],
      fields: 0,
    };
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
      const text = (n.textContent ?? "").trim();
      const el = n.parentElement;
      if (text === "" || el === null) continue;
      if (el.closest("script, style") !== null) continue;
      if (!el.checkVisibility({ visibilityProperty: true })) continue;
      const said = `<${el.tagName.toLowerCase()}> ${text.slice(0, 40)}`;
      if (el.closest(FIELD) !== null) continue;
      const control = el.closest(CONTROL);
      // The title is both readable text and the header's one toggle.
      const titleToggle =
        control?.matches("button[data-card-head-toggle]") === true &&
        control.parentElement?.matches('h2[data-slot="card-title"]') === true &&
        control.closest('[data-testid="kanban-card-detail"]') !== null;
      if (control !== null && !titleToggle) {
        out.controls++;
        if (effective(el) !== "none") out.selectableControls.push(said);
        continue;
      }
      out.readable++;
      if (effective(el) === "none") out.unselectable.push(said);
    }
    for (const field of root.querySelectorAll(FIELD)) {
      if (!field.checkVisibility({ visibilityProperty: true })) continue;
      out.fields++;
      if (effective(field) === "none")
        out.deadFields.push(field.tagName.toLowerCase());
    }
    return out;
  }, rootSelector);
}

/**
 * Whether the page cancels a finger dragged sideways across the question's
 * heading while its text is selected, as a selection handle's drag is. The
 * selection is set by script, so this reads the same with selection off.
 */
function handleDragCancelled(page: Page): Promise<boolean> {
  return page
    .getByTestId("kanban-card-detail")
    .getByRole("heading", { name: HEADLINE })
    .evaluate((el) => {
      // Anchored in the text node, as a long-press anchors it: the lock lets
      // a selection anchored on the element itself through. The heading's
      // words sit inside its rendered Markdown (DL-464).
      const text = document
        .createTreeWalker(el, NodeFilter.SHOW_TEXT)
        .nextNode();
      if (!(text instanceof Text)) throw new Error("heading holds no text");
      const range = document.createRange();
      range.setStart(text, 0);
      range.setEnd(text, 5);
      const selection = getSelection();
      selection?.removeAllRanges();
      selection?.addRange(range);
      const r = el.getBoundingClientRect();
      const send = (type: string, dx: number) => {
        const at = { clientX: r.left + 12 + dx, clientY: r.top + 10 };
        const e = new Event(type, { bubbles: true, cancelable: true });
        Object.defineProperty(e, "touches", { value: [at] });
        Object.defineProperty(e, "changedTouches", { value: [at] });
        el.dispatchEvent(e);
        return e.defaultPrevented;
      };
      send("touchstart", 0);
      const cancelled = send("touchmove", 40);
      send("touchend", 40);
      selection?.removeAllRanges();
      return cancelled;
    });
}

/** The word a double-click on the question's heading selects. */
async function doubleClickWord(page: Page): Promise<string> {
  const heading = page
    .getByTestId("kanban-card-detail")
    .getByRole("heading", { name: HEADLINE });
  await page.evaluate(() => getSelection()?.removeAllRanges());
  // The thread scrolls under the card's own header, and a long question opened
  // above the reply box leaves its heading scrolled out of sight. A person
  // scrolls to the word before pressing it; a press at the coordinates of text
  // nobody can see lands on whatever covers them.
  await heading.scrollIntoViewIfNeeded();
  const box = await heading.boundingBox();
  if (box === null) throw new Error("heading not laid out");
  // Inside the first word, whatever the line wraps to.
  const x = box.x + 12;
  const y = box.y + 10;
  const hit = await heading.evaluate(
    (el, at) => el.contains(document.elementFromPoint(at.x, at.y)),
    { x, y },
  );
  expect(hit, "the press lands on the question's heading").toBe(true);
  await page.mouse.dblclick(x, y);
  return page.evaluate(() => (getSelection()?.toString() ?? "").trim());
}

test.describe("phone: text selects and copies (live devserver)", () => {
  test("a board card's text selects, its controls do not, and a copy pastes", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo);
    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.id}"]`);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    const question = detail.getByRole("listitem", { name: HEADLINE });
    // The box opens folded (DL-605 item 3); opened, its field is read too.
    await openPinnedBox(detail);
    const box = detail.getByRole("textbox", {
      name: `Your reply to: ${HEADLINE}`,
    });
    await expect(box).toBeVisible();
    await question.getByRole("button", { name: /^Show full question/ }).click();
    // Text in no landmark, paragraph or heading: what the page's own default
    // decides, which everything on the card is nested too deep to show.
    await page.evaluate(() => {
      const bare = document.createElement("div");
      bare.innerHTML = "<span>Text in a bare element</span>";
      document.body.appendChild(bare);
    });

    // Without the phone's stylesheet: the page's default refuses the bare
    // element, and the card's own text already selects, as on the desktop.
    // The board page's own heading and run badge around the card are the
    // desktop's chrome, so the card is read on its own.
    const before = await survey(page, "body");
    expect(
      before.unselectable,
      "the page's default refuses the bare element",
    ).toContain("<span> Text in a bare element");
    const cardBefore = await survey(page, '[data-testid="kanban-card-detail"]');
    expect(cardBefore.readable, "the card shows text to read").toBeGreaterThan(
      8,
    );
    expect(cardBefore.unselectable, "every card text selects").toEqual([]);
    expect(await doubleClickWord(page), "a card's word selects").toBe("Which");
    await page.evaluate(() => getSelection()?.removeAllRanges());
    // The card is in the board's own area (DL-460), under no panel's scroll
    // lock, so nothing here cancels a handle's drag even before the phone's
    // handling; a dialog's lock is what `keepSelectionDrag` answers.
    expect(
      await handleDragCancelled(page),
      "no panel's scroll lock over the card",
    ).toBe(false);

    await loadPhoneEntry(page);
    expect(
      await handleDragCancelled(page),
      "a handle's drag reaches the handle",
    ).toBe(false);

    const after = await survey(page, "body");
    expect(after.readable).toBeGreaterThan(8);
    expect(after.unselectable, "every read text selects").toEqual([]);
    expect(after.controls, "the card shows controls").toBeGreaterThan(3);
    expect(
      after.selectableControls,
      "other control labels do not select",
    ).toEqual([]);
    const titleToggle = detail.locator(
      'h2[data-slot="card-title"] > button[data-card-head-toggle]',
    );
    await expect(titleToggle).toHaveCount(1);
    expect(
      await titleToggle.evaluate((el) => getComputedStyle(el).webkitUserSelect),
      "the title toggle is selectable text",
    ).toBe("text");
    expect(after.fields).toBeGreaterThan(0);
    expect(after.deadFields, "every field takes a selection").toEqual([]);

    // The gesture itself: a double-click is the mouse's word selection.
    const word = await doubleClickWord(page);
    expect(word, "a word of the question is selected").toBe("Which");
    await page.screenshot({
      path: testInfo.outputPath(`selected-${testInfo.project.name}.png`),
    });

    // Nothing on the page cancels the events a long-press is made of.
    const cancelled = await detail
      .getByRole("heading", { name: HEADLINE })
      .evaluate((el) => {
        const r = el.getBoundingClientRect();
        const touch = { clientX: r.left + 12, clientY: r.top + 10 };
        return [
          "touchstart",
          "touchmove",
          "touchend",
          "pointerdown",
          "mousedown",
          "selectstart",
          "contextmenu",
        ].filter((type) => {
          const e = new Event(type, { bubbles: true, cancelable: true });
          const touches = type === "touchend" ? [] : [touch];
          Object.defineProperty(e, "touches", { value: touches });
          Object.defineProperty(e, "changedTouches", { value: [touch] });
          el.dispatchEvent(e);
          return e.defaultPrevented;
        });
      });
    expect(cancelled, "events a handler cancelled over read text").toEqual([]);

    // Copy what is selected, paste it into the answer box.
    expect(await doubleClickWord(page)).toBe("Which");
    await page.keyboard.press("ControlOrMeta+c");
    await box.click();
    await page.keyboard.press("ControlOrMeta+v");
    await expect(box).toHaveValue("Which");
    await page.screenshot({
      path: testInfo.outputPath(`pasted-${testInfo.project.name}.png`),
    });

    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("settings text selects under a region that turns selection off", async ({
    page,
  }) => {
    await installTauriShellBridge(page, BACKEND_ADDR, {
      hylla_shipped_differences: "GET /shipped_differences",
      hylla_shipped_reset: "POST /shipped_reset",
    });
    await page.goto("/settings.html?tab=about", { waitUntil: "load" });
    await expect(page.getByRole("tabpanel")).toBeVisible({ timeout: 30_000 });

    const before = await survey(page, "main");
    expect(before.readable, "the page shows text to read").toBeGreaterThan(2);
    expect(before.unselectable.length).toBeGreaterThan(0);

    await loadPhoneEntry(page);

    // The page is still filling in, so the two counts need not match.
    const after = await survey(page, "main");
    expect(after.readable).toBeGreaterThan(2);
    expect(after.unselectable, "every read text selects").toEqual([]);
    expect(after.selectableControls, "no control's label selects").toEqual([]);
    expect(after.deadFields).toEqual([]);

    // The tab strip is chrome, and stays so.
    const chrome = await survey(page, "header");
    expect(chrome.controls).toBeGreaterThan(0);
    expect(chrome.selectableControls).toEqual([]);
  });
});
