import { transitionsDone } from "./a11y-ipc";
import { AxeBuilder } from "./a11y-scan";
import { openCardHeader, openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./protocol-capture";
import { workWrite, workWrites } from "./work-writes";

/**
 * CARD TEXT IS MARKDOWN (DL-464): agents write it so, and every piece of it
 * is shown rendered, each switchable to its raw text and back. Against the
 * LIVE devserver (HYLLA.md §9), at phone and desktop widths, in Chromium and
 * WebKit (the engine the app renders with).
 *
 * The text is untrusted: an image in it is named, never fetched, and nothing
 * in it runs.
 */

const KANBAN_URL = "/kanban.html";
const ORCH = "e2e-orchestrator";
const EVIL = "evil.example";

/** A fence with no language, as agents paste a log. */
const FENCED = ["embed: provider 503 after 30s", "embed: stopped, 0 rows"];
const BODY = [
  "# Plan",
  "The strip needs **padding** on a phone.",
  "## Steps",
  "- one column at a time",
  "- `snap-x` stays",
  ["```", ...FENCED, "```"].join("\n"),
  `![a chart](https://${EVIL}/pixel.png)`,
  `<img src="https://${EVIL}/raw.png" alt="raw image">`,
].join("\n\n");
/** Starts below `#`, as agents often write: placed by its own top heading. */
const SECOND_BODY =
  "## Why\n\nThe strip needs **room**.\n\n### Detail\n\nOne column.";
const QUESTION = "Pad by **12px** or `16px`?";
const COMMENT = "_Measured_ on an **iPhone 17**.";
const ANSWER = "**16px**, to match the cards.";

test.describe("card text as Markdown (live devserver)", () => {
  test("every piece is rendered, fetches nothing, and switches to raw and back", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const fetched: string[] = [];
    page.on("request", (r) => {
      if (r.url().includes(EVIL)) fetched.push(r.url());
    });

    const key = `e2e-markdown-${project}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `Markdown ${project}`,
      body: BODY,
    }) as { node_id: string };
    const asked = workWrite("hylla_question_ask", {
      card_id: key,
      author: ORCH,
      title: QUESTION,
      body: "Say which, and **why**.",
    }) as { node_id: string };
    // No board tool writes as the person, so another agent answers.
    workWrite("hylla_question_answer", {
      question_id: asked.node_id,
      author: "reviewer",
      body: ANSWER,
    });
    workWrites(
      [
        [
          "hylla_card_comment",
          { card_id: key, agent_id: "builder", body: COMMENT },
        ],
      ],
      {
        cardKey: key,
        agentId: "builder",
      },
    );

    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    // The title read whole, as the person opens it (DL-607 item 1).
    await openCardHeader(detail);
    // The card opens on its comment; the rest is folded (DL-613), the
    // answered question to its line.
    await detail.getByRole("button", { name: "Show details" }).click();
    await detail
      .getByRole("button", { name: `Show question by ${ORCH}` })
      .click();
    await detail.getByRole("button", { name: /^Show full question/ }).click();

    // Rendered: the marks are gone and what they mean is drawn.
    const strong = detail.locator(
      '[data-card-text="rendered"] [data-streamdown="strong"]',
    );
    await expect(strong.filter({ hasText: "padding" })).toBeVisible();
    // The card's title stays the top heading: a `#` in its text goes one
    // level under the title, and reads smaller than it.
    await expect(
      detail.getByRole("heading", { level: 3, name: "Plan" }),
    ).toBeVisible();
    await expect(
      detail.getByRole("heading", { level: 4, name: "Steps" }),
    ).toBeVisible();
    const outline = await detail.evaluate((el) =>
      [...el.querySelectorAll<HTMLElement>("h1, h2, h3, h4, h5, h6")].map(
        (h) => ({
          level: Number(h.tagName[1]),
          words: h.textContent ?? "",
          markdown: h.hasAttribute("data-markdown-heading"),
          px: Number.parseFloat(getComputedStyle(h).fontSize),
        }),
      ),
    );
    expect(outline[0]).toMatchObject({
      level: 2,
      words: `Markdown ${project}`,
    });
    expect(outline.slice(1).filter((h) => h.level <= 2)).toEqual([]);
    for (const h of outline.filter((o) => o.markdown))
      expect(h.px, h.words).toBeLessThan(outline[0].px);
    // The questions lead the card at its sections' level.
    await expect(
      detail.getByRole("heading", { level: 3, name: "Pad by 12px or 16px?" }),
    ).toBeVisible();
    await expect(strong.filter({ hasText: "why" })).toBeVisible();
    await expect(strong.filter({ hasText: "16px" })).toBeVisible();
    await expect(
      detail.locator('[data-card-text="rendered"] em', { hasText: "Measured" }),
    ).toBeVisible();
    const shown = await detail.evaluate((el) => {
      const copy = el.cloneNode(true) as HTMLElement;
      for (const sw of copy.querySelectorAll("[data-markdown-view]"))
        sw.remove();
      return copy.innerText;
    });
    expect(shown).not.toContain("**");
    expect(shown).not.toContain("# Plan");

    // A fence is a block, one line per line, never the inline pill that ran
    // its lines together; and `code` in a line stays in the line.
    const fence = detail.locator('[data-card-text="rendered"] pre', {
      hasText: FENCED[0],
    });
    await expect(fence).toBeVisible();
    expect(await fence.evaluate((el) => (el as HTMLElement).innerText)).toBe(
      FENCED.join("\n"),
    );
    const lines = await fence.evaluate((el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      return new Set([...range.getClientRects()].map((r) => Math.round(r.top)))
        .size;
    });
    expect(lines).toBeGreaterThanOrEqual(FENCED.length);
    await expect(
      detail.locator('[data-card-text="rendered"] li code', {
        hasText: "snap-x",
      }),
    ).toBeVisible();
    await fence.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(`markdown-1b-fence-${project}.png`),
      animations: "disabled",
    });

    // Untrusted: named, not loaded.
    await expect(detail.locator("[data-unloaded-image]")).toHaveText([
      "Image not loaded: a chart",
      "Image not loaded: raw image",
    ]);
    await expect(detail.locator("img")).toHaveCount(0);

    // It fits the board's place: nothing runs off the side.
    expect(
      await detail.evaluate((el) => {
        const body = el.querySelector<HTMLElement>(
          '[data-testid="kanban-card-body"]',
        );
        return body === null ? -1 : body.scrollWidth - body.clientWidth;
      }),
    ).toBeLessThanOrEqual(0);
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    // Heading order is axe's best-practice rule, outside the WCAG tags above.
    const order = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withRules(["heading-order"])
      .analyze();
    expect(order.violations, JSON.stringify(order.violations, null, 2)).toEqual(
      [],
    );
    // Every switch's choices are big enough to hit (WCAG 2.5.8).
    const choices = detail.locator("[data-markdown-view] button");
    await expect(choices).toHaveCount(8);
    for (const box of await choices.evaluateAll((els) =>
      els.map((el) => el.getBoundingClientRect()),
    )) {
      expect(box.height).toBeGreaterThanOrEqual(24);
      expect(box.width).toBeGreaterThanOrEqual(24);
    }
    await page.screenshot({
      path: testInfo.outputPath(`markdown-1-rendered-${project}.png`),
      fullPage: true,
      animations: "disabled",
    });

    // One piece to raw: its text as written, the others still rendered.
    const comment = detail.getByRole("group", {
      name: "Show comment by builder as",
    });
    await comment.getByRole("button", { name: "Raw" }).click();
    await expect(comment.getByRole("button", { name: "Raw" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(detail.locator('[data-card-text="raw"]')).toHaveText([
      COMMENT,
    ]);
    const question = detail.getByRole("group", {
      name: "Show question by e2e-orchestrator as",
    });
    await question.getByRole("button", { name: "Raw" }).click();
    await expect(detail.locator("h3").filter({ hasText: "12px" })).toHaveText(
      QUESTION,
    );
    await expect(question.getByRole("button", { name: "Raw" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await comment.scrollIntoViewIfNeeded();
    // Colour transitions finished, so the picture shows the state it is in.
    await page.screenshot({
      path: testInfo.outputPath(`markdown-2-raw-${project}.png`),
      fullPage: true,
      animations: "disabled",
    });

    // And back.
    await comment.getByRole("button", { name: "Rendered" }).click();
    await question.getByRole("button", { name: "Rendered" }).click();
    await expect(detail.locator('[data-card-text="raw"]')).toHaveCount(0);
    await expect(
      detail.locator('[data-card-text="rendered"] em', { hasText: "Measured" }),
    ).toBeVisible();

    expect(fetched, fetched.join("\n")).toEqual([]);
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  // The comment box's own switch. The desktop app's window,
  // kept behind the developer's work, never matches :focus-visible, so the
  // ring is seen here, in a focused browser, reached by the keyboard alone.
  test("the comment box's Rendered / Raw switch is reached by the keyboard, shows its focus ring, and switches in place", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const key = `e2e-markdown-switch-${project}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `Compose switch ${project}`,
      body: "Plain.",
    }) as { node_id: string };

    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox");
    await box.click();
    await page.keyboard.type("Mail **evan@example.com** about `@Override`.");

    // Back from the box, key by key, to the switch on the label's line.
    const theSwitch = form.getByRole("group", { name: "Show your comment as" });
    const raw = theSwitch.getByRole("button", { name: "Raw" });
    const rendered = theSwitch.getByRole("button", { name: "Rendered" });
    for (let i = 0; i < 20; i += 1) {
      if (await raw.evaluate((el) => el === document.activeElement)) break;
      await page.keyboard.press("Shift+Tab");
    }
    await expect(raw).toBeFocused();
    await page.keyboard.press("Shift+Tab");
    await expect(rendered).toBeFocused();
    await transitionsDone(page);

    const ring = await rendered.evaluate((el) => {
      const s = getComputedStyle(el);
      return {
        visible: el.matches(":focus-visible"),
        style: s.outlineStyle,
        width: Number.parseFloat(s.outlineWidth),
        color: s.outlineColor,
        background: getComputedStyle(document.body).backgroundColor,
      };
    });
    expect(ring.visible).toBe(true);
    expect(ring.style).toBe("solid");
    expect(ring.width).toBeGreaterThanOrEqual(2);
    expect(ring.color).not.toBe(ring.background);
    expect(ring.color).not.toMatch(/rgba\(0, 0, 0, 0\)|transparent/);
    await theSwitch.screenshot({
      path: testInfo.outputPath(`markdown-4-switch-focus-${project}.png`),
      animations: "disabled",
    });
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-comment-form"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);

    // Pressed from the keyboard: the rendering in place, focus kept on the
    // switch, and back to the words as written.
    await page.keyboard.press("Space");
    await expect(rendered).toHaveAttribute("aria-pressed", "true");
    await expect(rendered).toBeFocused();
    const preview = form.getByRole("region", {
      name: "Preview of your comment",
    });
    await expect(preview).toBeVisible();
    await expect(
      preview.locator('[data-streamdown="strong"]', {
        hasText: "evan@example.com",
      }),
    ).toBeVisible();
    await expect(box).toBeHidden();
    await form.screenshot({
      path: testInfo.outputPath(`markdown-5-switch-rendered-${project}.png`),
      animations: "disabled",
    });
    const axeRendered = await new AxeBuilder({ page })
      .include('[data-testid="kanban-comment-form"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(
      axeRendered.violations,
      JSON.stringify(axeRendered.violations, null, 2),
    ).toEqual([]);
    await page.keyboard.press("Tab");
    await expect(raw).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(raw).toHaveAttribute("aria-pressed", "true");
    await expect(box).toHaveValue(
      "Mail **evan@example.com** about `@Override`.",
    );
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("text that starts at `##` sits one level under the title, skipping none", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const key = `e2e-markdown-h2-${project}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `Markdown from h2 ${project}`,
      body: SECOND_BODY,
    }) as { node_id: string };

    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await openCardHeader(detail);
    // Only Details: it opens with them open (DL-613).
    await expect(
      detail.getByRole("button", { name: "Hide details" }),
    ).toHaveAttribute("aria-expanded", "true");

    await expect(
      detail.getByRole("heading", { level: 3, name: "Why" }),
    ).toBeVisible();
    await expect(
      detail.getByRole("heading", { level: 4, name: "Detail" }),
    ).toBeVisible();
    const outline = await detail.evaluate((el) =>
      [...el.querySelectorAll<HTMLElement>("h1, h2, h3, h4, h5, h6")].map(
        (h) => ({
          level: Number(h.tagName[1]),
          words: h.textContent ?? "",
          markdown: h.hasAttribute("data-markdown-heading"),
          px: Number.parseFloat(getComputedStyle(h).fontSize),
        }),
      ),
    );
    expect(outline[0]).toMatchObject({
      level: 2,
      words: `Markdown from h2 ${project}`,
    });
    // Never more than one level deeper than the heading before it.
    outline.slice(1).forEach((h, i) => {
      expect(h.level, h.words).toBeLessThanOrEqual(outline[i].level + 1);
    });
    for (const h of outline.filter((o) => o.markdown))
      expect(h.px, h.words).toBeLessThan(outline[0].px);
    const order = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withRules(["heading-order"])
      .analyze();
    expect(order.violations, JSON.stringify(order.violations, null, 2)).toEqual(
      [],
    );
    await page.screenshot({
      path: testInfo.outputPath(`markdown-3-from-h2-${project}.png`),
      fullPage: true,
      animations: "disabled",
    });
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  // A card's web link. The desktop app's window, kept behind the developer's
  // work, never matches :focus-visible, so the link's ring is seen here,
  // reached by the keyboard alone. Open link is never pressed.
  test("a web link is reached by Tab, shows its focus ring, and its dialog wraps a long URL", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const popups: string[] = [];
    page.on("popup", (p) => popups.push(p.url()));
    const LONG = `https://example.com/reports/${"a-long-path-segment/".repeat(10)}?query=${"x".repeat(90)}#the-end`;
    const key = `e2e-markdown-link-${project}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `Link ring ${project}`,
      body: `Read [the guide](https://example.com/guide) first.\n\nSee [the long report](${LONG}).`,
    }) as { node_id: string };

    // The theme is read as the page loads, so each scheme gets its own load.
    const backgrounds: string[] = [];
    for (const colorScheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme });
      await page.goto(KANBAN_URL);
      const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
      await expect(opener).toBeAttached({ timeout: 30_000 });
      await opener.scrollIntoViewIfNeeded();
      await opener.click();
      const detail = page.getByTestId("kanban-card-detail");
      await expect(detail).toBeVisible();
      backgrounds.push(
        await page.evaluate(
          () => getComputedStyle(document.body).backgroundColor,
        ),
      );
      const guide = detail.getByRole("button", { name: "the guide" });
      await expect(guide).toBeVisible();
      for (let i = 0; i < 80; i += 1) {
        if (await guide.evaluate((el) => el === document.activeElement)) break;
        await page.keyboard.press("Tab");
      }
      await expect(guide).toBeFocused();
      await transitionsDone(page);
      const ring = await guide.evaluate((el) => {
        const s = getComputedStyle(el);
        return {
          visible: el.matches(":focus-visible"),
          style: s.outlineStyle,
          width: Number.parseFloat(s.outlineWidth),
          color: s.outlineColor,
        };
      });
      expect(ring.visible, colorScheme).toBe(true);
      expect(ring.style, colorScheme).toBe("solid");
      expect(ring.width, colorScheme).toBeGreaterThanOrEqual(2);
      expect(ring.color, colorScheme).not.toMatch(
        /rgba\(0, 0, 0, 0\)|transparent/,
      );
      await detail.screenshot({
        path: testInfo.outputPath(`link-1-focus-${colorScheme}-${project}.png`),
        animations: "disabled",
      });

      const long = detail.getByRole("button", { name: "the long report" });
      await page.keyboard.press("Tab");
      await expect(long).toBeFocused();
      await page.keyboard.press("Enter");
      const dialog = page.getByRole("dialog", { name: "Open external link?" });
      await expect(dialog).toBeVisible();
      await expect(
        dialog.getByRole("button", { name: "Cancel" }),
      ).toBeFocused();
      await expect(dialog).toContainText(
        "This link opens in your default browser.",
      );
      await expect(dialog).toContainText(LONG);
      await transitionsDone(page);
      // The whole URL stays inside the dialog and the dialog inside the
      // window: no sideways scroll at any width.
      const fit = await dialog.evaluate((el) => {
        const r = el.getBoundingClientRect();
        return {
          scrolls: el.scrollWidth > el.clientWidth,
          inside: r.left >= 0 && r.right <= window.innerWidth,
        };
      });
      expect(fit, colorScheme).toEqual({ scrolls: false, inside: true });
      const axe = await new AxeBuilder({ page })
        .include('[role="dialog"]')
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(
        axe.violations,
        `${colorScheme}: ${JSON.stringify(axe.violations, null, 2)}`,
      ).toEqual([]);
      await page.screenshot({
        path: testInfo.outputPath(
          `link-2-long-url-${colorScheme}-${project}.png`,
        ),
        animations: "disabled",
      });

      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
      await expect(long).toBeFocused();
    }
    // Both looks were really drawn, not one look twice.
    expect(new Set(backgrounds).size, backgrounds.join(" / ")).toBe(2);
    expect(popups).toEqual([]);
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
