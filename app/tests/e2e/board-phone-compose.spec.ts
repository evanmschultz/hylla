import { mkdirSync, realpathSync, rmSync } from "node:fs";
import path from "node:path";
import { transitionsDone } from "./a11y-ipc";
import {
  AxeBuilder,
  focusState,
  hasVisibleIndicator,
  snapshotRest,
} from "./a11y-scan";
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

/** A card with two comments, one plain and one in Markdown, and Details. */
function mint(info: TestInfo): string {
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
