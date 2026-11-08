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
const MATH = "$$\n\\frac{a^2}{b} = \\sqrt{c}\n$$";
/** Wider than a phone column: it must scroll inside itself, not the page. */
const WIDE_MATH = `$$\n${Array.from({ length: 80 }, (_, i) => `x_{${i}}`).join(" + ")}\n$$`;
/** Trusted-only commands, as someone else might write them. */
const HOSTILE_MATH = `$$\n\\href{https://${EVIL}/x}{open} \\includegraphics{https://${EVIL}/m.png}\n$$`;
/** A rule lowered far below its line: KaTeX's `maxSize` does not cap a raise. */
const RAISED_MATH = "$$\n\\rule[-50em]{1em}{1em}\n$$";
const DEEP_MATH = "$$\n\\rule[-500em]{1em}{1em}\n$$";
/** Raw HTML in the class Markdown gives inline math. */
const RAW_RAISEBOX =
  '<code class="language-math">\\raisebox{-30em}{SPOOFA}</code>';
/** The tallest a formula's box may stand, in CSS pixels: 20rem plus its padding. */
const MATH_CAP_PX = 20 * 16 + 8;
/** A title as raw HTML shaped like a Markdown formula block. */
const RAW_TITLE = String.raw`Math <pre><code class="language-math">\raisebox{-30em}{T}</code></pre> title`;
/** Everyday constructs whose rows or stacked parts must stand apart. */
const SHAPES = {
  matrix: String.raw`\begin{matrix}1\\2\\3\\4\end{matrix}`,
  pmatrix: String.raw`\begin{pmatrix}a & b\\ c & d\end{pmatrix}`,
  cases: String.raw`f(x)=\begin{cases}10 & x>0\\ 0 & \text{otherwise}\end{cases}`,
  aligned: String.raw`\begin{aligned}a &= b + c\\ d &= e\end{aligned}`,
  fraction: String.raw`\frac{a^2}{b} = \sqrt{c}`,
  sum: String.raw`\sum_{i=1}^{n} i^2`,
};
/** The least space between two table rows' glyphs, in ems: TeX's own is about 0.3. */
const MIN_ROW_GAP_EM = 0.2;
/** A scrollbar thin enough to stay quiet and wide enough to see and drag. */
const MIN_SCROLLBAR_PX = 6;
/** An augmented matrix: its column rule and row rule carry meaning. */
const RULED_MATH = String.raw`$$
\left[\begin{array}{c|c}1 & 2\\ \hline 3 & 4\end{array}\right]
$$`;
/** A numbered `align`: KaTeX puts empty cells around each row for its number. */
const NUMBERED_ALIGN = String.raw`$$
\begin{align}a &= b + c\\ ccc &= d\end{align}
$$`;
/** LaTeX KaTeX cannot read, long and with nowhere to break. */
const BROKEN_MATH = `$$\n\\frac{${"x".repeat(300)}\n$$`;
const QUESTION = "Pad by **12px** or `16px`?";
const COMMENT = "_Measured_ on an **iPhone 17**.";
const ANSWER = "**16px**, to match the cards.";

test.describe("card text as Markdown (live devserver)", () => {
  test("math renders in cards and comments in both palettes without page overflow", async ({
    page,
  }, testInfo) => {
    const key = `e2e-math-${testInfo.project.name}-${testInfo.repeatEachIndex}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: "Math proof",
      body: `A formula.\n\n${MATH}\n\nPay $5 or $10.\n\n${WIDE_MATH}`,
    }) as { node_id: string };
    workWrites(
      [
        [
          "hylla_card_comment",
          {
            card_id: key,
            agent_id: "builder",
            body: `${MATH}\n\n${HOSTILE_MATH}`,
          },
        ],
      ],
      { cardKey: key, agentId: "builder" },
    );
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await page.goto(KANBAN_URL);
      const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
      await opener.scrollIntoViewIfNeeded();
      await opener.click();
      const detail = page.getByTestId("kanban-card-detail");
      await openCardHeader(detail);
      await detail.getByRole("button", { name: "Show details" }).click();
      await expect(detail.locator(".katex")).toHaveCount(4);
      await expect(detail.locator("math mfrac")).toHaveCount(2);
      await expect(detail).toContainText("Pay $5 or $10.");
      await expect(
        detail.locator(`img, a[href*='${EVIL}'], [style*='${EVIL}']`),
      ).toHaveCount(0);
      const overflow = await detail.evaluate(
        (el) => el.scrollWidth - el.clientWidth,
      );
      expect(overflow).toBeLessThanOrEqual(0);
      // The wide formula scrolls inside itself, and the keyboard reaches it.
      const wide = detail.locator("[data-math-block]", {
        has: page.locator("annotation", { hasText: "x_{79}" }),
      });
      expect(await wide.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(
        true,
      );
      await wide.focus();
      await expect(wide).toBeFocused();
      await page.keyboard.press("ArrowRight");
      await expect
        .poll(() => wide.evaluate((el) => el.scrollLeft))
        .toBeGreaterThan(0);
      await page.keyboard.press("End");
      await expect
        .poll(() =>
          wide.evaluate(
            (el) => el.scrollWidth - el.clientWidth - el.scrollLeft,
          ),
        )
        .toBeLessThanOrEqual(1);
      await page.keyboard.press("Home");
      await expect.poll(() => wide.evaluate((el) => el.scrollLeft)).toBe(0);
      const axe = await new AxeBuilder({ page })
        .include('[data-testid="kanban-card-detail"]')
        .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(axe.violations).toEqual([]);
      await page.screenshot({
        path: testInfo.outputPath(
          `math-${scheme}-${testInfo.project.name}.png`,
        ),
        fullPage: true,
      });
    }
  });
  test("a formula with a huge raise stays in its own scrolling box, and raw HTML draws no math", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const key = `e2e-math-tall-${project}-${testInfo.repeatEachIndex}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: "Tall math",
      body: [
        "Above.",
        RAISED_MATH,
        "Middle.",
        DEEP_MATH,
        "Below.",
        `Spoof ${RAW_RAISEBOX} here.`,
        "Last line.",
        MATH,
      ].join("\n\n"),
    }) as { node_id: string };

    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await openCardHeader(detail);
    await expect(detail.locator("[data-math-block]")).toHaveCount(3);

    // Each raised rule is held in a box no taller than the cap, and scrolls.
    for (const raise of ["-50em", "-500em"]) {
      const block = detail.locator("[data-math-block]", {
        has: page.locator("annotation", { hasText: raise }),
      });
      const box = await block.evaluate((el) => ({
        height: el.getBoundingClientRect().height,
        scroll: el.scrollHeight - el.clientHeight,
      }));
      expect(box.height, raise).toBeLessThanOrEqual(MATH_CAP_PX);
      expect(box.scroll, raise).toBeGreaterThan(0);
      await block.focus();
      await expect(block).toBeFocused();
      await page.keyboard.press("ArrowDown");
      await expect
        .poll(() => block.evaluate((el) => el.scrollTop))
        .toBeGreaterThan(0);
      await page.keyboard.press("ArrowUp");
      await expect.poll(() => block.evaluate((el) => el.scrollTop)).toBe(0);
    }
    // The text after the raised rule sits right after its box: no empty gap.
    const raised = await detail
      .locator("[data-math-block]", {
        has: page.locator("annotation", { hasText: "-50em" }),
      })
      .boundingBox();
    const middle = await detail
      .locator("p", { hasText: /^Middle\.$/ })
      .boundingBox();
    if (raised === null || middle === null) throw new Error("not laid out");
    const gap = middle.y - (raised.y + raised.height);
    expect(gap).toBeGreaterThanOrEqual(0);
    expect(gap).toBeLessThanOrEqual(48);

    // A normal formula is whole: nothing clipped, nothing to scroll.
    const normal = detail.locator("[data-math-block]", {
      has: page.locator("mfrac"),
    });
    expect(
      await normal.evaluate((el) => el.scrollHeight - el.clientHeight),
    ).toBeLessThanOrEqual(1);

    // Raw HTML shaped as inline math stays code, inside its own line.
    const spoof = detail.locator("p", { hasText: "Spoof" });
    await expect(spoof.locator(".katex, math")).toHaveCount(0);
    await expect(spoof.locator("code")).toHaveText("\\raisebox{-30em}{SPOOFA}");
    const below = await spoof.evaluate((p) => {
      const line = p.getBoundingClientRect();
      return Math.max(
        ...[...p.querySelectorAll("*")].map(
          (el) => el.getBoundingClientRect().bottom - line.bottom,
        ),
      );
    });
    expect(below).toBeLessThanOrEqual(0);

    expect(
      await detail.evaluate((el) => el.scrollWidth - el.clientWidth),
    ).toBeLessThanOrEqual(0);
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await detail
      .locator("[data-math-block]", {
        has: page.locator("annotation", { hasText: "-50em" }),
      })
      .scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(`math-tall-${project}.png`),
      animations: "disabled",
    });
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("raw HTML math in a question's headline stays code in one line", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const key = `e2e-math-head-${project}-${testInfo.repeatEachIndex}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: RAW_TITLE,
      body: "Body.",
    }) as { node_id: string };
    // A headline is an `h3` drawn as one run of text: a formula block there
    // would be a focus stop inside a heading, with no height cap.
    workWrite("hylla_question_ask", {
      card_id: key,
      author: ORCH,
      title: String.raw`Pick <pre><code class="language-math">\rule[-50em]{1em}{1em}</code></pre> now`,
      body: "Say which.",
    });
    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    const head = detail.locator("h3", { hasText: "Pick" });
    await expect(head).toContainText(String.raw`\rule[-50em]{1em}{1em}`);
    await expect(head.locator(".katex, math, [data-math-block]")).toHaveCount(
      0,
    );
    expect(
      await head.evaluate((h) => h.getBoundingClientRect().height),
    ).toBeLessThanOrEqual(MATH_CAP_PX);
    // Nothing in the headline paints below it.
    expect(
      await head.evaluate((h) => {
        const line = h.getBoundingClientRect();
        return Math.max(
          ...[...h.querySelectorAll("*")].map(
            (el) => el.getBoundingClientRect().bottom - line.bottom,
          ),
        );
      }),
    ).toBeLessThanOrEqual(0);
    // The other one-line places show a title as its words, never as math:
    // the board's card and the open card's own heading.
    await expect(opener).toContainText(String.raw`\raisebox{-30em}{T}`);
    await expect(detail.getByRole("heading", { level: 2 })).toContainText(
      String.raw`\raisebox{-30em}{T}`,
    );
    await expect(
      page.locator(
        `[data-board-card-id="${card.node_id}"] :is(.katex, math), [data-testid="kanban-card-detail"] h2 :is(.katex, math)`,
      ),
    ).toHaveCount(0);
  });

  test("matrix rows stand apart, and fractions, cases, aligned rows and limits keep their shape", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const key = `e2e-math-rows-${project}-${testInfo.repeatEachIndex}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: "Math rows",
      body: Object.values(SHAPES)
        .map((tex) => `$$\n${tex}\n$$`)
        .join("\n\n"),
    }) as { node_id: string };
    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await openCardHeader(detail);
    await expect(detail.locator("[data-math-block]")).toHaveCount(
      Object.keys(SHAPES).length,
    );
    for (const [name, tex] of Object.entries(SHAPES)) {
      const block = detail.locator("[data-math-block]", {
        has: page.locator("annotation", { hasText: tex }),
      });
      const shape = await block.evaluate((el) => {
        const box = (n: Element) => n.getBoundingClientRect();
        // The drawn rows of each table: the space between one row's glyphs
        // and the next row's, in CSS pixels. Below zero, they overlap.
        const rowGaps = [...el.querySelectorAll("mtable")].flatMap((table) => {
          const rows = [...table.children].filter((r) => r.localName === "mtr");
          const ink = rows.map((row) => {
            const glyphs = [...row.querySelectorAll("mi, mn, mo, mtext")].map(
              box,
            );
            return {
              top: Math.min(...glyphs.map((g) => g.top)),
              bottom: Math.max(...glyphs.map((g) => g.bottom)),
            };
          });
          return ink.slice(1).map((row, i) => row.top - ink[i].bottom);
        });
        // A fraction's top sits above its bottom; a limit clears its sign.
        const stacked = [...el.querySelectorAll("mfrac, munderover")].flatMap(
          (n) => {
            const [a, b, c] = [...n.children].map(box);
            return n.localName === "mfrac"
              ? [b.top - a.bottom]
              : [b.top - a.bottom, a.top - c.bottom];
          },
        );
        // Where each column's cells start or end, as KaTeX aligns them: the
        // spread across rows, in CSS pixels. Zero is a straight column.
        const columnSpread = [...el.querySelectorAll("mtable")].flatMap(
          (table) => {
            const align = (table.getAttribute("columnalign") ?? "").split(" ");
            const rows = [...table.children].filter(
              (r) => r.localName === "mtr",
            );
            return align.flatMap((side, i) => {
              if (side !== "left" && side !== "right") return [];
              const edges = rows.map((row) => {
                const cell = row.children[i];
                const glyphs = [...cell.querySelectorAll("mi, mn, mo, mtext")]
                  .map(box)
                  .filter((g) => g.width > 0);
                return side === "left"
                  ? Math.min(...glyphs.map((g) => g.left))
                  : Math.max(...glyphs.map((g) => g.right));
              });
              return [Math.max(...edges) - Math.min(...edges)];
            });
          },
        );
        return {
          rowGaps,
          stacked,
          columnSpread,
          font: Number.parseFloat(getComputedStyle(el).fontSize),
        };
      });
      for (const spread of shape.columnSpread)
        expect(spread, `${name} column edge`).toBeLessThanOrEqual(1);
      if (name === "aligned" || name === "cases")
        expect(shape.columnSpread.length, name).toBeGreaterThan(0);
      for (const gap of shape.rowGaps)
        expect(gap, `${name} row gap`).toBeGreaterThanOrEqual(
          shape.font * MIN_ROW_GAP_EM,
        );
      for (const gap of shape.stacked)
        expect(gap, `${name} stacked`).toBeGreaterThanOrEqual(0);
      if (name === "matrix" || name === "pmatrix" || name === "cases")
        expect(shape.rowGaps.length, name).toBeGreaterThan(0);
    }
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await detail
        .locator("[data-math-block]")
        .first()
        .scrollIntoViewIfNeeded();
      await page.screenshot({
        path: testInfo.outputPath(`math-rows-${scheme}-${project}.png`),
        animations: "disabled",
      });
    }
  });

  test("an overflowing formula shows a fade and a scrollbar, and one that fits shows neither", async ({
    page,
    browserName,
  }, testInfo) => {
    // Playwright starts headless Chromium with `--hide-scrollbars`, so only
    // WebKit, the engine the app renders with, can show the drawn bar here.
    const bars = browserName === "webkit";
    const project = testInfo.project.name;
    const key = `e2e-math-cue-${project}-${testInfo.repeatEachIndex}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: "Math cue",
      body: [MATH, WIDE_MATH, DEEP_MATH].join("\n\n"),
    }) as { node_id: string };
    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await openCardHeader(detail);
    const cue = (tex: string) =>
      detail
        .locator("[data-math-block]", {
          has: page.locator("annotation", { hasText: tex }),
        })
        .evaluate((el: HTMLElement) => {
          const style = getComputedStyle(el);
          const borders = (a: string, b: string) =>
            Number.parseFloat(style.getPropertyValue(a)) +
            Number.parseFloat(style.getPropertyValue(b));
          return {
            more: el.getAttribute("data-more") ?? "",
            mask: style.maskImage || style.webkitMaskImage || "none",
            // A scrollbar that is drawn takes room from the content box.
            barX:
              el.offsetHeight -
              el.clientHeight -
              borders("border-top-width", "border-bottom-width"),
            barY:
              el.offsetWidth -
              el.clientWidth -
              borders("border-left-width", "border-right-width"),
          };
        });
    const fits = await cue("\\frac{a^2}{b}");
    expect(fits).toEqual({ more: "", mask: "none", barX: 0, barY: 0 });
    const wide = await cue("x_{79}");
    expect(wide.more).toBe("x");
    expect(wide.mask).toContain("gradient");
    if (bars) expect(wide.barX).toBeGreaterThanOrEqual(MIN_SCROLLBAR_PX);
    const deep = await cue("-500em");
    expect(deep.more).toContain("y");
    expect(deep.mask).toContain("gradient");
    if (bars) expect(deep.barY).toBeGreaterThanOrEqual(MIN_SCROLLBAR_PX);
    // At its end a formula has nothing more to show, so the fade goes.
    const wideBlock = detail.locator("[data-math-block]", {
      has: page.locator("annotation", { hasText: "x_{79}" }),
    });
    await wideBlock.focus();
    await page.keyboard.press("End");
    await expect.poll(() => wideBlock.getAttribute("data-more")).toBe("");
    await expect
      .poll(() =>
        wideBlock.evaluate(
          (el) =>
            getComputedStyle(el).maskImage ||
            getComputedStyle(el).webkitMaskImage ||
            "none",
        ),
      )
      .toBe("none");
    await page.keyboard.press("Home");
    await expect.poll(() => wideBlock.getAttribute("data-more")).toBe("x");
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await wideBlock.scrollIntoViewIfNeeded();
      await page.screenshot({
        path: testInfo.outputPath(`math-cue-${scheme}-${project}.png`),
        animations: "disabled",
      });
    }
  });

  test("an array keeps its rules, a numbered align keeps its columns, and a formula KaTeX cannot read stays inside the card", async ({
    page,
    browserName,
  }, testInfo) => {
    const project = testInfo.project.name;
    const key = `e2e-math-rules-${project}-${testInfo.repeatEachIndex}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: "Math rules",
      body: [
        RULED_MATH,
        NUMBERED_ALIGN,
        BROKEN_MATH,
        BROKEN_MATH,
        "After.",
      ].join("\n\n"),
    }) as { node_id: string };
    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await openCardHeader(detail);
    await expect(detail.getByText("After.")).toBeVisible();

    // WebKit, the engine the app renders with, draws a table's rules as
    // borders on its rows and cells. Chromium's MathML draws no table rules.
    const rules = await detail
      .locator("[data-math-block]", {
        has: page.locator("annotation", { hasText: "\\hline" }),
      })
      .evaluate((el) => {
        const parts = [...el.querySelectorAll("mtable, mtr, mtd")].map((n) =>
          getComputedStyle(n),
        );
        const width = (v: string) => Number.parseFloat(v) || 0;
        return {
          column: parts.some(
            (s) =>
              (width(s.borderLeftWidth) > 0 && s.borderLeftStyle !== "none") ||
              (width(s.borderRightWidth) > 0 && s.borderRightStyle !== "none"),
          ),
          row: parts.some(
            (s) =>
              (width(s.borderTopWidth) > 0 && s.borderTopStyle !== "none") ||
              (width(s.borderBottomWidth) > 0 &&
                s.borderBottomStyle !== "none"),
          ),
        };
      });
    if (browserName === "webkit")
      expect(rules).toEqual({ column: true, row: true });

    // Each row's `=` starts at the same place, as `align` sets them.
    const equals = await detail
      .locator("[data-math-block]", {
        has: page.locator("annotation", { hasText: "begin{align}" }),
      })
      .evaluate((el) =>
        [...el.querySelectorAll("mtr")].map((row) => {
          const mo = [...row.querySelectorAll("mo")].find(
            (m) => m.textContent === "=",
          );
          return mo ? mo.getBoundingClientRect().left : Number.NaN;
        }),
      );
    expect(equals).toHaveLength(2);
    expect(Math.abs(equals[0] - equals[1])).toBeLessThanOrEqual(1);

    // A formula KaTeX cannot read shows its source, each on its own line,
    // and never widens the card.
    const errors = detail.locator(".katex-error");
    await expect(errors).toHaveCount(2);
    const [first, second] = await errors.evaluateAll((els) =>
      els.map((e) => e.getBoundingClientRect().top),
    );
    expect(second).toBeGreaterThan(first);
    expect(
      await detail.evaluate((el) => el.scrollWidth - el.clientWidth),
    ).toBeLessThanOrEqual(0);
    expect(
      await page.evaluate(
        () =>
          document.documentElement.scrollWidth -
          document.documentElement.clientWidth,
      ),
    ).toBeLessThanOrEqual(0);
    await detail.locator("[data-math-block]").first().scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(`math-rules-${project}.png`),
      animations: "disabled",
    });
  });

  test("a scrolling formula shows its focus ring, and its cue follows new text and a narrower box", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const key = `e2e-math-ring-${project}-${testInfo.repeatEachIndex}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: "Math ring",
      body: [MATH, WIDE_MATH].join("\n\n"),
    }) as { node_id: string };
    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await openCardHeader(detail);
    const block = (tex: string) =>
      detail.locator("[data-math-block]", {
        has: page.locator("annotation", { hasText: tex }),
      });
    const fits = block("\\frac{a^2}{b}");
    const wide = block("x_{79}");
    await expect(wide).toHaveAttribute("data-more", "x");

    // Pixels inside a 4 px band around the block that change when it takes
    // keyboard focus, per pixel of its outline: the ring as a person sees it.
    const scratch = await page.context().newPage();
    await scratch.setContent("<!doctype html><canvas></canvas>");
    const ring = async (target: typeof wide): Promise<number> => {
      // Arrive by the keyboard, as a person does, so the ring is drawn.
      await target.focus();
      await page.keyboard.press("Tab");
      await page.keyboard.press("Shift+Tab");
      await expect(target).toBeFocused();
      expect(await target.evaluate((el) => el.matches(":focus-visible"))).toBe(
        true,
      );
      const box = await target.boundingBox();
      if (box === null) throw new Error("formula not laid out");
      const pad = 4;
      const clip = {
        x: box.x - pad,
        y: box.y - pad,
        width: box.width + 2 * pad,
        height: box.height + 2 * pad,
      };
      const on = await page.screenshot({ clip, animations: "disabled" });
      await target.evaluate((el) => (el as HTMLElement).blur());
      const off = await page.screenshot({ clip, animations: "disabled" });
      const changed = await scratch.evaluate(
        async ([a, b, pad, width]) => {
          const pixels = async (b64: string) => {
            const img = new Image();
            img.src = `data:image/png;base64,${b64}`;
            await img.decode();
            const c = document.createElement("canvas");
            c.width = img.width;
            c.height = img.height;
            const g = c.getContext("2d");
            if (g === null) throw new Error("no 2d context");
            g.drawImage(img, 0, 0);
            return g.getImageData(0, 0, c.width, c.height);
          };
          const [x, y] = [await pixels(a), await pixels(b)];
          const band = Math.round((pad * x.width) / width);
          let count = 0;
          for (let r = 0; r < x.height; r += 1)
            for (let col = 0; col < x.width; col += 1) {
              const inner =
                r >= band &&
                r < x.height - band &&
                col >= band &&
                col < x.width - band;
              if (inner) continue;
              const i = (r * x.width + col) * 4;
              const d =
                Math.abs(x.data[i] - y.data[i]) +
                Math.abs(x.data[i + 1] - y.data[i + 1]) +
                Math.abs(x.data[i + 2] - y.data[i + 2]);
              if (d > 60) count += 1;
            }
          return count;
        },
        [on.toString("base64"), off.toString("base64"), pad, clip.width] as [
          string,
          string,
          number,
          number,
        ],
      );
      return changed / (2 * (box.width + box.height));
    };
    const control = await ring(fits);
    expect(control, "a formula that fits shows a ring").toBeGreaterThan(1);
    const scrolling = await ring(wide);
    expect(
      scrolling,
      "a scrolling formula's ring is as whole as one that fits",
    ).toBeGreaterThanOrEqual(control * 0.75);
    await scratch.close();

    // New text in the same places: each cue follows its new formula with no
    // scroll and no change in the box's size.
    workWrite("hylla_card_edit", {
      card_key: key,
      author: ORCH,
      body: [WIDE_MATH, MATH].join("\n\n"),
    });
    const blocks = detail.locator("[data-math-block]");
    await expect(
      blocks.first().locator("annotation", { hasText: "x_{79}" }),
    ).toBeAttached({ timeout: 30_000 });
    await expect(blocks.first()).toHaveAttribute("data-more", "x");
    await expect(blocks.nth(1)).toHaveAttribute("data-more", "");

    // A narrower box: the formula that fit now has more to see.
    await blocks.nth(1).evaluate((el) => {
      (el as HTMLElement).style.maxWidth = "2rem";
    });
    await expect(blocks.nth(1)).toHaveAttribute("data-more", "x");
  });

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
