import { type APIResponse, devices, type Locator } from "@playwright/test";
import { compactLayout } from "../real-app/compact-layout";
import { AxeBuilder } from "./a11y-scan";
import { backendRoute } from "./backend";
import { ownCard } from "./board-own-card";
import { ownStamp } from "./board-own-column";
import { boardCardInReach, wholeColumnDrawn } from "./board-tile";
import { openCardHeader, pickCardAction } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import {
  expect,
  type Page,
  type Route,
  type TestInfo,
  test,
} from "./protocol-capture";
import { workWrite } from "./work-writes";

/**
 * Sub-cards on the board against the LIVE devserver (DL-665 items 1-3):
 * inside their parent with a bubble counting them by column, as their own
 * cards with a chip naming the parent once that view is on, and put under a
 * card and taken out again from the card's own actions. Every viewport runs
 * it, WebKit's too: the phone renders this same screen.
 *
 * The cards are this spec's own. The separate view is the person's one
 * setting every spec shares, so it is never flipped here: the page is shown
 * it by the board's answer, as the Archived lane spec shows its lane.
 */

const KANBAN_URL = "/kanban.html";

/** Where a run asked for them, screenshots of each state, else nowhere. */
async function shot(page: Page, info: TestInfo, name: string): Promise<void> {
  const dir = process.env.HYLLA_NESTING_SHOTS;
  if (dir === undefined) return;
  await page.screenshot({
    path: `${dir}/${name}-${info.project.name}.png`,
    fullPage: false,
  });
}

/**
 * A parent in Backlog with three sub-cards, two of them in other columns; the
 * first asks an open question, the second has a sub-card of its own.
 */
function family(info: TestInfo, title = "Release plan") {
  const parent = ownCard(info, "nest-parent", {
    column: "backlog",
    title,
    body: "A parent made by board-nesting.spec.ts.",
  });
  const stamp = ownStamp(info);
  const kids = ["ready", "done", "backlog"].map((column, i) => {
    const key = `e2e-nest-kid${i}-${stamp}`.toLowerCase();
    const made = workWrite("hylla_card_create", {
      card_id: key,
      author: "orchestrator",
      column,
      title: `${["Check the build", "Write the notes", "A sub-card whose long title has to wrap on a phone without widening anything"][i]} ${stamp}`,
      body: "A sub-card made by board-nesting.spec.ts.",
      parent_card_id: parent.key,
    }) as { node_id: string };
    return { key, id: made.node_id };
  });
  workWrite("hylla_question_ask", {
    card_id: kids[0].key,
    author: "orchestrator",
    title: "Which build?",
    body: "Which build should the notes name?",
  });
  const grandchild = workWrite("hylla_card_create", {
    card_id: `e2e-nest-grand-${stamp}`.toLowerCase(),
    author: "orchestrator",
    column: "ready",
    title: `A card under a sub-card ${stamp}`,
    body: "A sub-card's sub-card made by board-nesting.spec.ts.",
    parent_card_id: kids[1].key,
  }) as { node_id: string };
  return {
    parent,
    kids: kids.map((k) => k.id),
    kidKeys: kids.map((k) => k.key),
    grandchild: grandchild.node_id,
  };
}

async function noSideScroll(page: Page): Promise<void> {
  const seen = await page.evaluate(() => {
    const root = document.documentElement;
    // What reaches past the page's right edge, so a failure names it. The
    // column strip scrolls on its own, so what it clips is left out; a
    // positioned box placed from outside the strip escapes that clip.
    const strip = document.querySelector("[data-column-strip]");
    const clipped = (e: HTMLElement) => {
      if (strip === null || !strip.contains(e)) return false;
      const position = getComputedStyle(e).position;
      if (position === "fixed") return false;
      if (position !== "absolute") return true;
      return e.offsetParent !== null && strip.contains(e.offsetParent);
    };
    const past = [...document.body.querySelectorAll<HTMLElement>("*")]
      .filter((e) => !clipped(e))
      .filter((e) => e.getBoundingClientRect().right > root.clientWidth + 0.5)
      .slice(0, 5)
      .map((e) => ({
        right: e.getBoundingClientRect().right,
        html: e.outerHTML.slice(0, 160),
      }));
    return {
      scrollWidth: root.scrollWidth,
      clientWidth: root.clientWidth,
      past,
    };
  });
  expect(seen.scrollWidth, JSON.stringify(seen)).toBeLessThanOrEqual(
    seen.clientWidth,
  );
}

/**
 * A compact sub-card row as drawn: at most two lines of controls, none on
 * another, all inside the row, the row no taller than two touch targets.
 */
async function expectCompact(row: Locator, where: string) {
  const geometry = await row.evaluate((element) => {
    const box = (e: Element) => {
      const r = e.getBoundingClientRect();
      return { left: r.left, right: r.right, top: r.top, bottom: r.bottom };
    };
    const header = element.querySelector("[data-card-header] > div");
    const title = header?.querySelector(":scope > div");
    const chip = header?.querySelector("select")?.parentElement?.parentElement;
    const column = element.closest("[data-column]");
    if (!header || !title || !chip || !column)
      throw new Error("no header, title box, state chip or column");
    const styles = getComputedStyle(element);
    const probe = document.createElement("span");
    probe.style.cssText =
      "position:absolute;height:var(--touch-target);width:0";
    element.append(probe);
    const rowHeight =
      probe.getBoundingClientRect().height +
      2 * parseFloat(getComputedStyle(chip).borderTopWidth);
    probe.remove();
    const open = element.querySelector("[data-sub-card-id]");
    if (!open) throw new Error("no open button");
    return {
      openWidth: open.getBoundingClientRect().width,
      screen: window.innerWidth,
      column: box(column),
      title: box(title),
      bounds: box(element),
      controls: Array.from(
        header.querySelectorAll(
          "button, select, [data-card-kind-colour], [data-sub-card-attention]",
        ),
      ).map(box),
      rowHeight,
      gap: parseFloat(getComputedStyle(header).rowGap),
      padding:
        parseFloat(styles.paddingTop) +
        parseFloat(styles.paddingBottom) +
        parseFloat(styles.borderTopWidth) +
        parseFloat(styles.borderBottomWidth),
    };
  });
  const result = compactLayout(
    geometry.bounds,
    geometry.controls,
    geometry.rowHeight,
    geometry.gap,
    geometry.padding,
  );
  const detail = JSON.stringify({ where, geometry, result });
  expect(geometry.controls.length, detail).toBeGreaterThanOrEqual(3);
  expect(result.rows, detail).toBeLessThanOrEqual(2);
  expect(result.overlap, detail).toBe(false);
  expect(result.contained, detail).toBe(true);
  expect(result.bounded, detail).toBe(true);
  // About fourteen characters of title, as the mockup's cut rows show.
  expect(geometry.openWidth, detail).toBeGreaterThanOrEqual(112);
  return { ...geometry, rows: result.rows, detail };
}

test.describe("native-sized state picker (live devserver)", () => {
  test.use({
    viewport: devices["iPhone SE"].viewport,
    userAgent: devices["iPhone SE"].userAgent,
    deviceScaleFactor: devices["iPhone SE"].deviceScaleFactor,
    isMobile: true,
    hasTouch: true,
  });

  test("fits selected state text with the mobile select font and padding", async ({
    page,
  }, info) => {
    const { parent } = family(info, "Phone select sizing");
    const boardRequests: unknown[] = [];
    page.on("request", (request) => {
      if (new URL(request.url()).pathname.startsWith("/kanban_board"))
        boardRequests.push({ event: "request", url: request.url() });
    });
    page.on("response", (response) => {
      if (new URL(response.url()).pathname.startsWith("/kanban_board"))
        boardRequests.push({
          event: "response",
          url: response.url(),
          status: response.status(),
        });
    });
    page.on("requestfailed", (request) => {
      if (new URL(request.url()).pathname.startsWith("/kanban_board"))
        boardRequests.push({
          event: "failed",
          url: request.url(),
          failure: request.failure(),
        });
    });
    await page.goto(KANBAN_URL);
    const tile = page.locator(`[data-board-tile="${parent.id}"]`);
    try {
      await expect(tile).toBeVisible();
    } catch (error) {
      await info.attach("state-picker-board-requests", {
        body: JSON.stringify(boardRequests, null, 2),
        contentType: "application/json",
      });
      throw error;
    }
    await tile.scrollIntoViewIfNeeded();
    const picker = tile.getByRole("combobox").first();
    for (const [label, column] of [
      ["Backlog", "backlog"],
      ["Waiting on you", "waiting_on_human"],
    ] as const) {
      await picker.selectOption({ label });
      // A pick puts the card at the end of that column, even its own: the
      // test's pick fires a change a person's same pick never does. On the
      // shared board that end is past what the column draws, so the person
      // scrolls down to it.
      await expect(
        page
          .getByRole("status")
          .filter({ hasText: `Moved “${parent.title}” to place` })
          .filter({ hasText: ` in ${label}.` }),
      ).toHaveCount(1);
      // Said once the move is made, while the board is read again; the pick
      // stays off until that read is drawn.
      await expect(tile.locator("select[disabled]")).toHaveCount(0);
      await boardCardInReach(page, column, parent.id);
      await expect(picker.locator("option:checked")).toHaveText(label);
      const measured = await picker.evaluate((select: HTMLSelectElement) => {
        const style = getComputedStyle(select);
        const text = document.createElement("span");
        text.style.font = style.font;
        text.style.whiteSpace = "pre";
        text.textContent = select.selectedOptions[0].textContent;
        document.body.append(text);
        const textWidth = text.getBoundingClientRect().width;
        text.remove();
        return {
          font: style.font,
          paddingLeft: style.paddingLeft,
          paddingRight: style.paddingRight,
          scrollWidth: select.scrollWidth,
          width: select.getBoundingClientRect().width,
          required:
            textWidth +
            parseFloat(style.paddingLeft) +
            parseFloat(style.paddingRight) +
            20,
        };
      });
      expect(measured.width, JSON.stringify(measured)).toBeGreaterThanOrEqual(
        measured.required,
      );
      await shot(page, info, `mobile-select-${label.replaceAll(" ", "-")}`);
    }
  });
});

test.describe("sub-cards (live devserver)", () => {
  test("bounds compact rows at phone, iPad and desktop viewports", async ({
    page,
  }, info) => {
    const { parent, kids } = family(info);
    await page.goto(KANBAN_URL);
    for (const width of [320, 375, 768, 1280]) {
      await page.setViewportSize({ width, height: 900 });
      const tile = page.locator(`[data-board-tile="${parent.id}"]`);
      await expect(tile).toBeVisible({ timeout: 30_000 });
      await tile.scrollIntoViewIfNeeded();
      for (const id of [kids[0], kids[2]]) {
        const row = tile.locator(`[data-sub-card-row="${id}"]`);
        await expect(row).toBeVisible();
        const seen = await expectCompact(row, JSON.stringify({ width, id }));
        // As the mockup draws it: a row with only a title and its state is
        // one line wherever the column has its full width; the title is
        // cut, never the state.
        if (id === kids[2] && width >= 768)
          expect(seen.rows, seen.detail).toBe(1);
      }
      await noSideScroll(page);
      await shot(page, info, `compact-width-${width}`);
    }
  });
  test("the narrowest rows stay on screen: long title, longest kind, question and draft at 320 and 375", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { parent, kids, kidKeys } = family(info);
    // kids[0] asks a question; give it the longest shipped kind and a draft.
    workWrite("hylla_card_style", {
      card_key: kidKeys[0],
      author: "orchestrator",
      kind: "attention",
    });
    await page.addInitScript((id) => {
      localStorage.setItem(
        `hylla:field-draft:board-comment:${encodeURIComponent(id)}`,
        "A comment not sent yet",
      );
    }, kids[0]);
    for (const width of [320, 375]) {
      await page.setViewportSize({ width, height: 700 });
      await page.goto(KANBAN_URL);
      const tile = page.locator(`[data-board-tile="${parent.id}"]`);
      await expect(tile).toBeVisible({ timeout: 30_000 });
      await tile.scrollIntoViewIfNeeded();
      await expect(
        tile.locator(
          `[data-sub-card-row="${kids[0]}"] [data-card-kind-colour]`,
        ),
      ).toHaveText("Attention");
      await expect(
        tile.locator(
          `[data-sub-card-row="${kids[0]}"] [data-sub-card-attention] .sr-only`,
        ),
      ).toHaveText("1 open question · Unsent draft");
      for (const id of [kids[0], kids[2]]) {
        const row = tile.locator(`[data-sub-card-row="${id}"]`);
        const seen = await expectCompact(row, JSON.stringify({ width, id }));
        const detail = JSON.stringify({ width, id, seen });
        // The whole column, so its state chips, fits the screen: nothing to
        // scroll sideways to read one card.
        expect(seen.column.left, detail).toBeGreaterThanOrEqual(-0.5);
        expect(seen.column.right, detail).toBeLessThanOrEqual(
          seen.screen + 0.5,
        );
        // The title's room never pushes past its own row.
        expect(seen.title.right, detail).toBeLessThanOrEqual(
          seen.bounds.right + 0.5,
        );
      }
      // The short marks are read whole, never cut to "D…".
      const cut = await tile
        .locator(`[data-sub-card-row="${kids[0]}"]`)
        .evaluate((row) =>
          [
            ...row.querySelectorAll<HTMLElement>(
              "[data-sub-card-attention], [data-card-kind-colour]",
            ),
          ].map((e) => ({
            text: e.textContent,
            cut: e.scrollWidth > e.clientWidth,
          })),
        );
      expect(cut.length, JSON.stringify(cut)).toBe(2);
      expect(
        cut.filter((c) => c.cut),
        JSON.stringify({ width, cut }),
      ).toEqual([]);
      await shot(page, info, `narrowest-${width}`);
    }
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
  test("sit inside their parent, counted by column, and open from there", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { parent, kids, grandchild } = family(info);
    await page.goto(KANBAN_URL);
    const tile = page.locator(`[data-board-tile="${parent.id}"]`);
    await expect(tile).toBeVisible({ timeout: 30_000 });
    await tile.scrollIntoViewIfNeeded();
    for (const kid of kids) {
      await expect(tile.locator(`[data-sub-card-id="${kid}"]`)).toBeVisible();
      // Never a tile of its own while its parent is on the board.
      await expect(page.locator(`[data-board-card-id="${kid}"]`)).toHaveCount(
        0,
      );
    }
    // Only direct sub-cards in the tile; the sub-card's own is counted on
    // its row (DL-684 item 6).
    await expect(
      page.locator(`[data-sub-card-id="${grandchild}"]`),
    ).toHaveCount(0);
    await expect(
      tile.locator(`[data-sub-card-id="${kids[1]}"]`),
    ).toHaveAccessibleName(/sub-card in Done, 1 sub-card: 1 in Ready$/);
    const bubble = tile.locator("[data-sub-card-counts]").first();
    await expect(bubble).toContainText("Sub-cards");
    await expect(
      page.locator(`[data-board-card-id="${parent.id}"]`),
    ).toHaveAccessibleName(/3 sub-cards: 1 in Backlog, 1 in Ready, 1 in Done/);
    // A sub-card keeps its own marks: its open question shows on its row and
    // is said in its name (DL-684 item 4).
    const asking = tile.locator(`[data-sub-card-id="${kids[0]}"]`);
    await expect(asking).toHaveAccessibleName(/, 1 open question/);
    await expect(
      tile.locator(
        `[data-sub-card-row="${kids[0]}"] [data-sub-card-attention]`,
      ),
    ).toContainText("1 open question");
    // Column counts name the tiles in that column, not rows in another.
    for (const column of ["ready", "done"]) {
      // A long column draws only what is near view; scrolled to its end, it
      // draws every tile it holds.
      await wholeColumnDrawn(page, column);
      await expect
        .poll(async () => {
          const count = Number(
            await page.getByTestId(`kanban-count-${column}`).textContent(),
          );
          const tiles = await page
            .locator(`[data-column="${column}"] [data-board-card-id]`)
            .count();
          return count - tiles;
        })
        .toBe(0);
    }
    await noSideScroll(page);
    // Every sub-card row is a full touch target.
    for (const kid of kids) {
      const box = await tile
        .locator(`[data-sub-card-id="${kid}"]`)
        .boundingBox();
      expect(box?.height ?? 0).toBeGreaterThanOrEqual(24);
    }
    await shot(page, info, "e2e-nested");
    const scan = await new AxeBuilder({ page })
      .include(`[data-board-tile="${parent.id}"]`)
      .analyze();
    expect(scan.violations).toEqual([]);

    await tile.locator(`[data-sub-card-id="${kids[0]}"]`).click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await openCardHeader(detail);
    await expect(
      detail.locator('[data-slot="card-description"]'),
    ).toContainText(`under “${parent.title}”`);

    // Opening each card reaches only the next level.
    await page.getByTestId("kanban-card-back").click();
    await page.locator(`[data-board-card-id="${parent.id}"]`).click();
    await expect(detail).toBeVisible();
    const tree = detail.getByRole("list", {
      name: `Sub-cards of ${parent.title}`,
    });
    await expect(tree).toBeVisible();
    for (const id of kids)
      await expect(tree.locator(`[data-sub-card-id="${id}"]`)).toBeVisible();
    await expect(
      tree.locator(`[data-sub-card-id="${grandchild}"]`),
    ).toHaveCount(0);
    await shot(page, info, "e2e-tree");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("put under a card and taken out again from the card's own actions", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const parent = ownCard(info, "nest-target", {
      column: "ready",
      title: "Target parent",
      body: "A parent made by board-nesting.spec.ts.",
    });
    const loose = ownCard(info, "nest-loose", {
      column: "backlog",
      title: "Loose card",
      body: "A card made by board-nesting.spec.ts.",
    });
    await page.goto(KANBAN_URL);
    const button = page.locator(`[data-board-card-id="${loose.id}"]`);
    await expect(button).toBeVisible({ timeout: 30_000 });
    await button.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await pickCardAction(page, detail, "Put under a card…");
    const pick = page.getByTestId("kanban-card-parent-pick");
    await expect(pick).toBeVisible();
    await pick.getByLabel("Find a card").fill(parent.title);
    await shot(page, info, "e2e-attach-picker");
    await pick.locator(`[data-parent-choice="${parent.id}"]`).click();
    await expect(page.getByTestId("kanban-answer-status")).toHaveText(
      `Put under “${parent.title}”.`,
    );
    // The new parent's row arrives above the bar with the next board read and
    // moves Back down; press Back once it has.
    await expect(
      detail
        .getByRole("navigation", { name: "Card breadcrumb" })
        .getByRole("button", { name: parent.title, exact: true }),
    ).toBeVisible({ timeout: 30_000 });
    await page.getByTestId("kanban-card-back").click();
    const tile = page.locator(`[data-board-tile="${parent.id}"]`);
    await expect(tile.locator(`[data-sub-card-id="${loose.id}"]`)).toBeVisible({
      timeout: 30_000,
    });
    await tile.scrollIntoViewIfNeeded();
    await shot(page, info, "e2e-attached");

    await tile.locator(`[data-sub-card-id="${loose.id}"]`).click();
    await expect(detail).toBeVisible();
    await pickCardAction(page, detail, `Take out from under “${parent.title}”`);
    await expect(page.getByTestId("kanban-answer-status")).toHaveText(
      `Taken out from under “${parent.title}”.`,
    );
    await page.getByTestId("kanban-card-back").click();
    await expect(
      page.locator(`[data-board-card-id="${loose.id}"]`),
    ).toBeVisible({ timeout: 30_000 });
    await shot(page, info, "e2e-detached");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("as their own cards, each wears a chip naming its parent", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { parent, kids } = family(
      info,
      "A parent whose long title has to wrap inside the chip on a phone",
    );
    await page.route(backendRoute("/kanban_board_since"), async (route) => {
      const res = await route.fetch();
      const body = (await res.json()) as {
        looks: { sub_cards_separate?: boolean } | null;
      };
      if (body.looks !== null) body.looks.sub_cards_separate = true;
      await route.fulfill({ response: res, json: body });
    });
    await page.goto(KANBAN_URL);
    const kid = page.locator(`[data-board-card-id="${kids[2]}"]`);
    await expect(kid).toBeVisible({ timeout: 30_000 });
    await expect(
      page.locator(
        `[data-board-tile="${parent.id}"] [data-sub-card-id="${kids[2]}"]`,
      ),
    ).toBeVisible();
    const chip = kid.locator("[data-parent-chip]");
    await expect(chip).toHaveText(`Under ${parent.title}`);
    // The chip wraps rather than cuts: all of it fits inside its box.
    expect(
      await chip.evaluate((e) => ({
        cut: e.scrollWidth > e.clientWidth,
        ellipsis: getComputedStyle(e).textOverflow === "ellipsis",
      })),
    ).toEqual({ cut: false, ellipsis: false });
    await kid.scrollIntoViewIfNeeded();
    await noSideScroll(page);
    await shot(page, info, "e2e-separate");
    await page.unrouteAll({ behavior: "ignoreErrors" });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});

/**
 * The entropy pass on the nested board: what a hurried or unlucky person
 * meets. Each case once failed or could fail; each stays as a test.
 */
test.describe("sub-cards under stress (live devserver)", () => {
  /**
   * Whether a board read's answer holds card `id` under card `parent`: some
   * object in it names `id` as its own id and `parent` in one of its fields.
   */
  function showsUnder(answer: unknown, id: string, parent: string): boolean {
    if (Array.isArray(answer))
      return answer.some((a) => showsUnder(a, id, parent));
    if (answer === null || typeof answer !== "object") return false;
    const fields = Object.entries(answer as Record<string, unknown>);
    const own = fields.some(
      ([k, v]) =>
        (k === "id" || k === "card_id" || k === "node_id") && v === id,
    );
    if (own && fields.some(([k, v]) => k.includes("parent") && v === parent))
      return true;
    return fields.some(([, v]) => showsUnder(v, id, parent));
  }

  /** `n` cards, each under the one before, the first under none. */
  function chain(info: TestInfo, n: number) {
    const stamp = ownStamp(info);
    const columns = ["backlog", "ready", "done"];
    const made: { key: string; id: string; title: string }[] = [];
    for (let i = 0; i < n; i += 1) {
      const key = `e2e-chain${i}-${stamp}`.toLowerCase();
      const title = `Chain level ${i} ${stamp}`;
      const card = workWrite("hylla_card_create", {
        card_id: key,
        author: "orchestrator",
        column: columns[i % columns.length],
        title,
        body: "A link of a deep chain made by board-nesting.spec.ts.",
        ...(i === 0 ? {} : { parent_card_id: made[i - 1].key }),
      }) as { node_id: string };
      made.push({ key, id: card.node_id, title });
    }
    return made;
  }

  test("a deep chain: every opened level shows only its child without squeezing titles", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const links = chain(info, 16);
    await page.goto(KANBAN_URL);
    const tile = page.locator(`[data-board-tile="${links[0].id}"]`);
    await expect(tile).toBeVisible({ timeout: 30_000 });
    await expect(tile.locator("[data-sub-card-id]")).toHaveCount(1);
    await noSideScroll(page);
    await page.locator(`[data-board-card-id="${links[0].id}"]`).click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    for (let level = 1; level < links.length; level += 1) {
      const child = detail.locator(`[data-sub-card-id="${links[level].id}"]`);
      await expect(child).toBeVisible();
      await expect(detail.locator("[data-sub-card-id]")).toHaveCount(1);
      const geometry = await detail.evaluate((element) => {
        const header = element
          .querySelector('[data-slot="card-header"]')
          ?.getBoundingClientRect();
        const box = element.getBoundingClientRect();
        return { headerHeight: header?.height ?? 0, panelHeight: box.height };
      });
      expect(
        geometry.headerHeight,
        JSON.stringify({ level, ...geometry }),
      ).toBeLessThan(geometry.panelHeight);
      await child.click();
      await expect(detail.locator('[data-slot="card-title"]')).toContainText(
        links[level].title,
      );
    }
    await expect(detail.locator("[data-sub-card-id]")).toHaveCount(0);
    await expect(
      detail.getByRole("navigation", { name: "Card breadcrumb" }),
    ).toContainText(links[0].title);
    const breadcrumb = detail.getByRole("navigation", {
      name: "Card breadcrumb",
    });
    await expect(breadcrumb.getByRole("button")).toHaveCount(15);
    const current = breadcrumb.locator('[aria-current="page"]');
    expect(
      await current.evaluate((element) => {
        const item = element.getBoundingClientRect();
        const nav = element.closest("nav")?.getBoundingClientRect();
        if (!nav) return false;
        return item.right <= nav.right + 1 && item.right > nav.left;
      }),
    ).toBe(true);
    const firstAncestor = breadcrumb.getByRole("button").first();
    await firstAncestor.focus();
    await expect(firstAncestor).toBeFocused();
    expect(
      await firstAncestor.evaluate((element) => {
        const item = element.getBoundingClientRect();
        const nav = element.closest("nav")?.getBoundingClientRect();
        if (!nav) return false;
        return item.left >= nav.left - 1 && item.left < nav.right;
      }),
    ).toBe(true);
    await noSideScroll(page);
    await shot(page, info, "e2e-deep-chain");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a loop that became possible after the list was read is refused in words that name no card", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const a = ownCard(info, "loop-a", {
      column: "backlog",
      title: "Loop end A",
      body: "A card made by board-nesting.spec.ts.",
    });
    const b = ownCard(info, "loop-b", {
      column: "ready",
      title: "Loop end B",
      body: "A card made by board-nesting.spec.ts.",
    });
    await page.goto(KANBAN_URL);
    await page.locator(`[data-board-card-id="${a.id}"]`).click({
      timeout: 30_000,
    });
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await pickCardAction(page, detail, "Put under a card…");
    const pick = page.getByTestId("kanban-card-parent-pick");
    await pick.getByLabel("Find a card").fill(b.title);
    const choice = pick.locator(`[data-parent-choice="${b.id}"]`);
    await expect(choice).toBeVisible();
    // The list is read. The page's next board read is held until the click,
    // so it cannot learn of the change below first and drop B from the list:
    // the person clicks a list read before the change, as the title says. A
    // pass starts with the mark and runs one at a time, so once one mark is
    // held no read is in flight.
    const held: Route[] = [];
    let holding = true;
    const markRoute = backendRoute("/kanban_board_mark");
    await page.route(markRoute, async (route) => {
      if (holding) held.push(route);
      else await route.continue();
    });
    await expect
      .poll(() => held.length, { timeout: 30_000 })
      .toBeGreaterThan(0);
    // Meanwhile someone else puts B under A.
    workWrite("hylla_card_reparent", {
      card_key: b.key,
      author: "orchestrator",
      parent_card_key: a.key,
    });
    await choice.click();
    const alert = page.getByTestId("kanban-card-actions-error");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toContainText("would make a loop");
    await expect(alert).not.toContainText(b.title);
    await expect(alert).not.toContainText(a.id);
    await shot(page, info, "e2e-loop-refused");
    holding = false;
    for (const route of held.splice(0)) await route.continue();
    await page.unroute(markRoute);
    // The browser logs the one refused write; anything else is the page's own.
    const refusedWrite =
      "Failed to load resource: the server responded with a status of 400 (Bad Request)";
    expect(
      errors.filter((e) => e === refusedWrite),
      errors.join("\n"),
    ).toHaveLength(1);
    expect(
      errors.filter((e) => e !== refusedWrite),
      errors.join("\n"),
    ).toEqual([]);
  });

  test("attached, taken out and attached again in quick turns: the board and the thread end true", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const p = ownCard(info, "quick-p", {
      column: "ready",
      title: "Quick parent",
      body: "A card made by board-nesting.spec.ts.",
    });
    const q = ownCard(info, "quick-q", {
      column: "done",
      title: "Quick other",
      body: "A card made by board-nesting.spec.ts.",
    });
    const kid = ownCard(info, "quick-kid", {
      column: "backlog",
      title: "Quick kid",
      body: "A card made by board-nesting.spec.ts.",
    });
    await page.goto(KANBAN_URL);
    await page.locator(`[data-board-card-id="${kid.id}"]`).click({
      timeout: 30_000,
    });
    const detail = page.getByTestId("kanban-card-detail");
    const status = page.getByTestId("kanban-answer-status");
    const attach = async (to: { id: string; title: string }) => {
      await pickCardAction(page, detail, "Put under a card…");
      const pick = page.getByTestId("kanban-card-parent-pick");
      await pick.getByLabel("Find a card").fill(to.title);
      await pick.locator(`[data-parent-choice="${to.id}"]`).click();
      await expect(status).toHaveText(`Put under “${to.title}”.`);
    };
    await attach(p);
    await pickCardAction(page, detail, `Take out from under “${p.title}”`);
    await expect(status).toHaveText(`Taken out from under “${p.title}”.`);
    await attach(q);
    await attach(p);
    await expect(page.getByTestId("kanban-card-actions-error")).toHaveCount(0);
    // The thread says each turn, every parent by its title.
    const thread = detail.getByTestId("kanban-card-body");
    await expect
      .poll(async () => (await thread.textContent()) ?? "", {
        timeout: 30_000,
      })
      .toMatch(
        new RegExp(
          [
            `Put under “${p.title}”`,
            `Taken out from under “${p.title}”`,
            `Put under “${q.title}”`,
            `Moved from under “${q.title}” to under “${p.title}”`,
          ].join("[\\s\\S]*"),
        ),
      );
    await page.getByTestId("kanban-card-back").click();
    const tile = page.locator(`[data-board-tile="${p.id}"]`);
    await expect(tile.locator(`[data-sub-card-id="${kid.id}"]`)).toBeVisible({
      timeout: 30_000,
    });
    await expect(
      page.locator(`[data-board-tile="${q.id}"] [data-sub-card-id]`),
    ).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a board read that left before the last change lands after it: the next change still goes through", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const p = ownCard(info, "late-p", {
      column: "ready",
      title: "Late parent",
      body: "A card made by board-nesting.spec.ts.",
    });
    const q = ownCard(info, "late-q", {
      column: "done",
      title: "Late other",
      body: "A card made by board-nesting.spec.ts.",
    });
    const kid = ownCard(info, "late-kid", {
      column: "backlog",
      title: "Late kid",
      body: "A card made by board-nesting.spec.ts.",
    });
    await page.goto(KANBAN_URL);
    await page.locator(`[data-board-card-id="${kid.id}"]`).click({
      timeout: 30_000,
    });
    const detail = page.getByTestId("kanban-card-detail");
    const status = page.getByTestId("kanban-answer-status");
    const thread = detail.getByTestId("kanban-card-body");
    const attach = async (to: { id: string; title: string }) => {
      await pickCardAction(page, detail, "Put under a card…");
      const pick = page.getByTestId("kanban-card-parent-pick");
      await pick.getByLabel("Find a card").fill(to.title);
      await pick.locator(`[data-parent-choice="${to.id}"]`).click();
      await expect(status).toHaveText(`Put under “${to.title}”.`);
    };
    // The open card is read whole after each change, and those reads run side
    // by side. The first whole read that shows the kid under P is answered at
    // once and held, so it lands after the read the take-out starts.
    const held: { route: Route; answer: APIResponse }[] = [];
    let holding = true;
    await page.route(backendRoute("/kanban_card\\?"), async (route) => {
      const answer = await route.fetch();
      if (holding && showsUnder(await answer.json(), kid.id, p.id)) {
        holding = false;
        held.push({ route, answer });
      } else await route.fulfill({ response: answer });
    });
    await attach(p);
    await expect.poll(() => held.length, { timeout: 30_000 }).toBe(1);
    await pickCardAction(page, detail, `Take out from under “${p.title}”`);
    await expect(status).toHaveText(`Taken out from under “${p.title}”.`);
    // The take-out's own whole read lands first, then the one from before it.
    await expect
      .poll(() => thread.textContent(), { timeout: 30_000 })
      .toContain(`Taken out from under “${p.title}”`);
    // The board behind the open card stays drawn. It shows the kid as a card
    // of its own once it has the take-out.
    const underP = page.locator(
      `[data-board-tile="${p.id}"] [data-sub-card-id="${kid.id}"]`,
    );
    const own = page.locator(`[data-board-card-id="${kid.id}"]`);
    await expect(own).toHaveCount(1, { timeout: 30_000 });
    await expect(underP).toHaveCount(0);
    for (const h of held) {
      const landed = page.waitForResponse(
        (r) => r.url() === h.route.request().url(),
      );
      await h.route.fulfill({ response: h.answer });
      await landed;
    }
    // Two frames: the page has read the late answer and drawn what it chose.
    // Read once, never retried: the older read must not put the kid back.
    await page.evaluate(
      () =>
        new Promise<void>((done) =>
          requestAnimationFrame(() => requestAnimationFrame(() => done())),
        ),
    );
    expect(await underP.count()).toBe(0);
    expect(await own.count()).toBe(1);
    await attach(q);
    await expect(page.getByTestId("kanban-card-actions-error")).toHaveCount(0);
    await page.unrouteAll({ behavior: "ignoreErrors" });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("at 320 wide, nested rows and chips stay inside the screen", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    await page.setViewportSize({ width: 320, height: 640 });
    const { parent } = family(
      info,
      "Averyveryverylongparenttitlewithnospacesatalltobreakon",
    );
    await page.goto(KANBAN_URL);
    const tile = page.locator(`[data-board-tile="${parent.id}"]`);
    await expect(tile).toBeVisible({ timeout: 30_000 });
    await tile.scrollIntoViewIfNeeded();
    await noSideScroll(page);
    // Nothing drawn in the tile reaches past its column. The new-activity
    // dot sits out over a row's corner by design, inside the column's own
    // padding, so the column, not the row, is the edge.
    const outside = await tile.evaluate((t) => {
      const column = (
        t.closest("[data-column]") as HTMLElement
      ).getBoundingClientRect();
      return [...t.querySelectorAll<HTMLElement>("*")]
        .filter((e) => !e.classList.contains("sr-only"))
        .filter((e) => {
          const r = e.getBoundingClientRect();
          return (
            r.width > 0 &&
            (r.left < column.left - 0.5 || r.right > column.right + 0.5)
          );
        })
        .map((e) => e.outerHTML.slice(0, 160));
    });
    expect(outside).toEqual([]);
    await shot(page, info, "e2e-320");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
