import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { transitionsDone } from "./a11y-ipc";
import { entryHeadClashes } from "./entry-head";
import { foldBarFaults } from "./fold-bars";
import { pressOn } from "./press-on";
import { workWrite, workWrites } from "./work-writes";

/**
 * A FOLD BAR ON THE DESKTOP, against the live devserver (DL-564): the
 * keyboard folds it from the bar's one button, Space as well as Enter, and
 * the card's header is a fold bar of its own. The phone sizes are judged in
 * `board-phone-compose.spec.ts`; this is the desktop's width and engines.
 */

const ORCH = "e2e-orchestrator";
const WORDS = "The card's own words, folded until asked for.";

function desktopOnly(info: TestInfo): void {
  test.skip(!/1280x800/.test(info.project.name), "judged at the desktop size");
}

/** A card with Details, opened on the board. */
async function openCard(page: Page, info: TestInfo) {
  // The test's own id too: tests of one project run side by side.
  const key = `e2e-fold-keys-${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    // No word another spec looks a button up by: the board is shared, and
    // a role's name matches in part ("Keys" found "Open Fold keys …").
    title: `Folding ${info.project.name}`,
    body: WORDS,
  }) as { node_id: string };
  await page.goto("/kanban.html");
  const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  return page.getByTestId("kanban-card-detail");
}

async function picture(page: Page, info: TestInfo, name: string) {
  await transitionsDone(page);
  await page.screenshot({
    path: info.outputPath(`${name}-${info.project.name}.png`),
  });
}

test.describe("a fold bar on the desktop (live devserver)", () => {
  test("Space and Enter on a bar's button fold it, with its ring round the bar and the page still", async ({
    page,
  }, info) => {
    desktopOnly(info);
    const detail = await openCard(page, info);
    const press = detail.getByRole("button", { name: /^(Show|Hide) details$/ });
    const words = detail.getByText(WORDS);
    await expect(press).toHaveAttribute("aria-expanded", "false");

    // Reached by Tab, as a keyboard reaches it: from the card's header
    // onward, never by a focus() a person cannot make.
    await detail.getByTestId("kanban-card-head-toggle").focus();
    let reached = false;
    for (let i = 0; i < 12 && !reached; i++) {
      await page.keyboard.press("Tab");
      reached = await press.evaluate((el) => el === document.activeElement);
    }
    expect(reached, "Tab reaches the Details bar").toBe(true);
    const scrolled = () =>
      page.evaluate(() => ({
        page: document.scrollingElement?.scrollTop ?? 0,
        body:
          document.querySelector('[data-testid="kanban-card-body"]')
            ?.scrollTop ?? 0,
      }));
    const before = await scrolled();

    await page.keyboard.press(" ");
    await expect(press).toHaveAttribute("aria-expanded", "true");
    await expect(press).toHaveAccessibleName("Hide details");
    await expect(words).toBeVisible();
    await expect(press).toBeFocused();
    // Ringed round the whole bar.
    await expect(press).not.toHaveCSS("outline-style", "none");
    const bar = press.locator("xpath=..");
    expect(await press.boundingBox()).toEqual(await bar.boundingBox());
    // Space on a button presses it; it never scrolls what it sits in.
    expect(await scrolled()).toEqual(before);
    await picture(page, info, "details-open-by-space");

    await page.keyboard.press(" ");
    await expect(press).toHaveAttribute("aria-expanded", "false");
    await expect(words).toBeHidden();
    expect(await scrolled()).toEqual(before);
    await page.keyboard.press("Enter");
    await expect(press).toHaveAttribute("aria-expanded", "true");
  });

  test("the ring and the tint start left of the bar's words, which stay in line with the text under it", async ({
    page,
  }, info) => {
    desktopOnly(info);
    const detail = await openCard(page, info);
    const press = detail.getByRole("button", { name: "Show details" });
    const bar = press.locator("xpath=..");
    const word = bar.getByText("Details", { exact: true });
    const at = async () => ({
      bar: await bar.boundingBox(),
      word: await word.boundingBox(),
    });
    const still = await at();
    // The words in line with the card's other text: the "Comments" heading
    // starts at the column's edge.
    const column = await detail
      .getByRole("heading", { name: /^Comments/ })
      .boundingBox();
    expect(still.word?.x).toBeCloseTo(column?.x ?? Number.NaN, 0);
    // The bar starts 8px left of them, so its ring, 2px wide and 2px in,
    // leaves room before the first letter.
    expect((still.word?.x ?? 0) - (still.bar?.x ?? 0)).toBeCloseTo(8, 0);
    await bar.hover();
    await transitionsDone(page);
    const tint = await bar.evaluate(
      (el) => getComputedStyle(el).backgroundColor,
    );
    expect(tint).not.toBe("rgba(0, 0, 0, 0)");
    // Hovering moves nothing.
    expect(await at()).toEqual(still);
    await picture(page, info, "details-hover-tint");
    // And by the keyboard: the ring is drawn clear of the word.
    await page.mouse.move(0, 0);
    await detail.getByTestId("kanban-card-head-toggle").focus();
    for (let i = 0; i < 12; i++) {
      await page.keyboard.press("Tab");
      if (await press.evaluate((el) => el === document.activeElement)) break;
    }
    await expect(press).toBeFocused();
    await expect(press).not.toHaveCSS("outline-style", "none");
    expect(await page.evaluate(foldBarFaults)).toEqual([]);
    await picture(page, info, "details-ring");
  });

  test("every control on every bar stays inside it, clear of its ring and of each other, down to a narrow column", async ({
    page,
  }, info) => {
    desktopOnly(info);
    // The test's own id too: tests of one project run side by side.
    const key = `e2e-fold-narrow-${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `Narrow folding ${info.project.name}`,
      body: "The card's own **words**.",
    }) as { node_id: string };
    // Two others writing: Respond and Respond all, and the Markdown one also
    // Rendered and Raw, all on one bar.
    for (const [agentId, body] of [
      ["e2e-builder", "Plain words only."],
      ["e2e-reviewer", "Some **bold** words."],
    ] as const) {
      workWrites(
        [["hylla_card_comment", { card_id: key, agent_id: agentId, body }]],
        { cardKey: key, agentId },
      );
    }
    await page.goto("/kanban.html");
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await detail.getByRole("button", { name: "Show details" }).click();
    const marked = detail
      .locator("[data-entry-id]")
      .filter({ hasText: "e2e-reviewer" });
    await expect(
      marked.getByRole("group", { name: "Show comment by e2e-reviewer as" }),
    ).toBeVisible();
    await expect(
      marked.getByRole("button", { name: /^Respond all/ }),
    ).toBeVisible();
    // The app's own window sizes, and the board as the side column those
    // windows give it: 187px wide in a 480x700 window, measured.
    for (const [width, height] of [
      [800, 600],
      [480, 700],
      [360, 640],
      [280, 640],
      [240, 640],
      [220, 640],
    ]) {
      await page.setViewportSize({ width, height });
      await transitionsDone(page);
      expect(
        await page.evaluate(foldBarFaults),
        `fold bars at ${width}x${height}`,
      ).toEqual([]);
      for (const entry of await detail.locator("[data-entry-id]").all())
        expect(
          await entry.evaluate(entryHeadClashes),
          `a comment's first line at ${width}x${height}`,
        ).toEqual([]);
      // The comment's bar to its end, its arrow last, in the picture.
      await marked
        .locator("[data-fold-bar] [data-fold-arrow]")
        .scrollIntoViewIfNeeded();
      await picture(page, info, `narrow-bars-${width}x${height}`);
    }
  });

  test("the header is a fold bar: the room beside Card actions folds it, Space opens it", async ({
    page,
  }, info) => {
    desktopOnly(info);
    const detail = await openCard(page, info);
    const press = detail.getByTestId("kanban-card-head-toggle");
    await expect(press).toHaveAccessibleName("Hide header");
    const bar = press.locator("xpath=..");
    await expect(bar).toHaveAttribute("data-fold-bar", "");
    // The room past the last control on the top row, short of the arrow.
    const room = await bar.evaluate((el) => {
      const row = el.querySelector("[data-card-head-top]");
      const arrow = el.querySelector("[data-fold-arrow]");
      const controls = [...(row?.querySelectorAll("button") ?? [])].map((b) =>
        b.getBoundingClientRect(),
      );
      const a = arrow?.getBoundingClientRect();
      if (controls.length === 0 || a === undefined) return null;
      const last = controls.reduce((m, r) => (r.right > m.right ? r : m));
      const x = (last.right + a.left) / 2;
      const y = last.top + last.height / 2;
      return {
        x,
        y,
        width: a.left - last.right,
        on:
          document.elementFromPoint(x, y)?.hasAttribute("data-fold-press") ??
          false,
      };
    });
    expect(room, "the top row laid out").not.toBeNull();
    expect(room?.width ?? 0, "room beside the controls").toBeGreaterThan(16);
    expect(room?.on, "that room is the bar's own").toBe(true);
    await page.mouse.click(room?.x ?? 0, room?.y ?? 0);
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    await expect(press).toHaveAccessibleName("Show header");
    await picture(page, info, "header-folded-from-room");

    // Folded, its title is the bar: a press on it opens the header.
    await pressOn(page, detail.locator('[data-slot="card-title"]'));
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    // Card actions is still its own control, never a fold. Back is the
    // board header's arrow, above the card (DL-557 item 3).
    const actions = detail.getByTestId("kanban-card-actions");
    await expect(actions).toBeVisible();
    await expect(page.getByTestId("kanban-card-back")).toBeVisible();

    // And by the keyboard: the bar's button comes just before Card actions,
    // as the bar comes before what sits on it; Space folds it and opens it.
    await actions.focus();
    await page.keyboard.press("Shift+Tab");
    await expect(press).toBeFocused();
    await page.keyboard.press(" ");
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    await page.keyboard.press(" ");
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    await picture(page, info, "header-open-by-space");
  });
});
