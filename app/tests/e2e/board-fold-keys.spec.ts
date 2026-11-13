import { transitionsDone } from "./a11y-ipc";
import { boardTile } from "./board-tile";
import { entryHeadClashes } from "./entry-head";
import { foldBarFaults } from "./fold-bars";
import { pressOn } from "./press-on";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";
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
  const opener = await boardTile(page, card.node_id);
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
    // Only Details: the card opens with them open (DL-613).
    await expect(press).toHaveAttribute("aria-expanded", "true");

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
    await expect(press).toHaveAttribute("aria-expanded", "false");
    await expect(press).toHaveAccessibleName("Show details");
    await expect(words).toBeHidden();
    expect(await scrolled()).toEqual(before);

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

    await page.keyboard.press("Enter");
    await expect(press).toHaveAttribute("aria-expanded", "false");
    await expect(words).toBeHidden();
    expect(await scrolled()).toEqual(before);
  });

  // The real-app test reaches the title by trusted Tab in a background
  // window, where no :focus-visible ring can match; the ring is judged here.
  test("Tab to the card's title draws its ring, and Enter toggles the header", async ({
    page,
  }, info) => {
    desktopOnly(info);
    const detail = await openCard(page, info);
    const title = detail.getByTestId("kanban-card-head-toggle");
    await expect(title).toBeVisible();
    const opened = await title.getAttribute("aria-expanded");
    // From Back, the control before the title, as the real-app test starts.
    await detail.getByTestId("kanban-card-back").focus();
    let reached = false;
    for (let i = 0; i < 6 && !reached; i++) {
      await page.keyboard.press("Tab");
      reached = await title.evaluate((el) => el === document.activeElement);
    }
    expect(reached, "Tab reaches the card's title").toBe(true);
    const ring = await title.evaluate((el) => {
      const s = getComputedStyle(el);
      return {
        visible: el.matches(":focus-visible"),
        style: s.outlineStyle,
        width: Number.parseFloat(s.outlineWidth),
        color: s.outlineColor,
      };
    });
    expect(ring.visible, JSON.stringify(ring)).toBe(true);
    expect(ring.style, JSON.stringify(ring)).toBe("solid");
    expect(ring.width, JSON.stringify(ring)).toBeGreaterThanOrEqual(2);
    expect(ring.color, JSON.stringify(ring)).not.toBe("rgba(0, 0, 0, 0)");
    await picture(page, info, "title-ring");
    await page.keyboard.press("Enter");
    await expect(title).toHaveAttribute(
      "aria-expanded",
      opened === "true" ? "false" : "true",
    );
    await expect(title).toBeFocused();
  });

  test("the ring and the tint start left of the bar's words, which stay in line with the text under it", async ({
    page,
  }, info) => {
    desktopOnly(info);
    const detail = await openCard(page, info);
    // Open as the card opens (DL-613); the bar is the same either way.
    const press = detail.getByRole("button", { name: "Hide details" });
    const bar = press.locator("xpath=..");
    const word = bar.getByText("Details", { exact: true });
    const at = async () => ({
      bar: await bar.boundingBox(),
      word: await word.boundingBox(),
    });
    const still = await at();
    // The words in line with the card's other text: the edge of the body's
    // column, inside its padding.
    const column = await detail
      .getByTestId("kanban-card-body")
      .evaluate(
        (el) =>
          el.getBoundingClientRect().left +
          Number.parseFloat(getComputedStyle(el).paddingLeft),
      );
    expect(still.word?.x).toBeCloseTo(column, 0);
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
    const opener = await boardTile(page, card.node_id);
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

  test("the card's one bar: its title opens and folds the header, Space too, and draws no arrow (DL-607)", async ({
    page,
  }, info) => {
    desktopOnly(info);
    const detail = await openCard(page, info);
    const press = detail.getByTestId("kanban-card-head-toggle");
    const bar = detail.getByTestId("kanban-card-bar");
    await expect(press).toHaveAccessibleName(`Folding ${info.project.name}`);
    await expect(press).toHaveAttribute("aria-expanded", "false");
    await expect(bar.locator("[data-fold-arrow]")).toHaveCount(0);
    // One line, cut short: no taller than a touch target and its gaps.
    expect((await bar.boundingBox())?.height ?? 0).toBeLessThanOrEqual(52);

    // A press on the title opens the header; the actions keep their own.
    await pressOn(page, press);
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    await bar.getByRole("button", { name: "Card actions" }).click();
    await page
      .getByRole("menu")
      .getByRole("menuitem", { name: "Archive…" })
      .click();
    const ask = page.getByRole("alertdialog");
    await expect(ask).toBeVisible();
    await ask.getByRole("button", { name: "Cancel" }).click();
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    await picture(page, info, "header-open-by-press");

    // And by the keyboard: the title comes just after Back; Space folds it
    // and opens it.
    await bar.getByRole("button", { name: "Back" }).focus();
    await page.keyboard.press("Tab");
    await expect(press).toBeFocused();
    await page.keyboard.press(" ");
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    await page.keyboard.press(" ");
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    await picture(page, info, "header-open-by-space");
  });
});
