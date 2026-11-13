import { type APIResponse, devices, type Locator } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { backendRoute } from "./backend";
import { ownCard } from "./board-own-card";
import { ownStamp } from "./board-own-column";
import { boardTile, wholeColumnDrawn } from "./board-tile";
import { openCardHeader, pickCardAction } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { picture } from "./picture";
import {
  expect,
  type Page,
  type Route,
  type TestInfo,
  test,
} from "./protocol-capture";
import { workWrite } from "./work-writes";

/**
 * Sub-cards against the LIVE devserver (developer, card "Board UI Fixes",
 * 2026-11-12): never on the board's columns at any width, except as a search's
 * result, at any depth, saying the card it sits under; a card's details
 * say how many sub-cards sit directly under it; the opened card lists its
 * direct sub-cards only, and a sub-card's own sub-cards show only inside that
 * sub-card, opened; and a card is put under another and taken out again from
 * its own actions. Every viewport runs it, WebKit's too: the phone renders
 * this same screen.
 *
 * The cards are this spec's own. The stored sub-card view no longer changes
 * the board, so it is never flipped here.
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
    const title = `${["Check the build", "Write the notes", "A sub-card whose long title has to wrap on a phone without widening anything"][i]} ${stamp}`;
    const made = workWrite("hylla_card_create", {
      card_id: key,
      author: "orchestrator",
      column,
      title,
      body: "A sub-card made by board-nesting.spec.ts.",
      parent_card_id: parent.key,
    }) as { node_id: string };
    return { key, id: made.node_id, title };
  });
  workWrite("hylla_question_ask", {
    card_id: kids[0].key,
    author: "orchestrator",
    title: "Which build?",
    body: "Which build should the notes name?",
  });
  const grandTitle = `A card under a sub-card ${stamp}`;
  const grandchild = workWrite("hylla_card_create", {
    card_id: `e2e-nest-grand-${stamp}`.toLowerCase(),
    author: "orchestrator",
    column: "ready",
    title: grandTitle,
    body: "A sub-card's sub-card made by board-nesting.spec.ts.",
    parent_card_id: kids[1].key,
  }) as { node_id: string };
  return {
    parent,
    kids: kids.map((k) => k.id),
    kidKeys: kids.map((k) => k.key),
    kidTitles: kids.map((k) => k.title),
    grandchild: grandchild.node_id,
    grandTitle,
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
 * A board card's tile: its open button, its face and its details, its column
 * scrolled until the board draws it.
 */
async function tileOf(page: Page, id: string): Promise<Locator> {
  await boardTile(page, id);
  return page.locator(
    `[data-board-card-tile]:has([data-board-card-id="${id}"])`,
  );
}

/** A board card's opened details, opening them first. */
async function detailsOf(tile: Locator): Promise<Locator> {
  const toggle = tile.locator("[data-card-data-toggle]");
  if ((await toggle.getAttribute("aria-expanded")) !== "true")
    await toggle.click();
  const details = tile.locator("[data-card-data]");
  await expect(details).toBeVisible();
  return details;
}

/** The "Sub-cards" count in a board card's details, opening them first. */
async function subCardsIn(tile: Locator): Promise<Locator> {
  return (await detailsOf(tile)).locator("[data-card-data-sub-cards]");
}

/**
 * The open card's history, its fold opened first: what the board wrote as the
 * card changed, oldest first, apart from its thread. The fold is named by the
 * word `HISTORY_WORD` in `KanbanCardDetail.tsx` holds.
 */
async function historyOf(detail: Locator): Promise<Locator> {
  const fold = detail.getByRole("button", {
    name: /^(Show|Hide) history, \d+ changes?$/,
  });
  await expect(fold).toBeVisible({ timeout: 30_000 });
  if ((await fold.getAttribute("aria-expanded")) !== "true") await fold.click();
  await expect(fold).toHaveAttribute("aria-expanded", "true");
  return detail.getByTestId("kanban-history");
}

/** A card's tile on the board's columns, wherever the board is drawn. */
function onBoard(page: Page, id: string): Locator {
  return page.locator(`[data-column-strip] [data-board-card-id="${id}"]`);
}

/** No sub-card, nor any row or count of one, is drawn on the board's columns. */
async function noSubCardsOnBoard(
  page: Page,
  ids: readonly string[] = [],
): Promise<void> {
  for (const id of ids) await expect(onBoard(page, id)).toHaveCount(0);
  await expect(
    page.locator("[data-column-strip] [data-sub-card-id]"),
  ).toHaveCount(0);
  await expect(
    page.locator("[data-column-strip] [data-sub-card-counts]"),
  ).toHaveCount(0);
}

// On a phone narrower than its bar shows the state chip, an opened card moves
// from its "⋯" actions; a touch tablet shows the chip in the bar.
test.describe("native-sized state picker (live devserver)", () => {
  test.use({
    viewport: devices["iPad Mini"].viewport,
    userAgent: devices["iPad Mini"].userAgent,
    deviceScaleFactor: devices["iPad Mini"].deviceScaleFactor,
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
    // The board's face has no state picker (card "Board UI Fixes"): the
    // opened card's bar holds it.
    const opener = page.locator(`[data-board-card-id="${parent.id}"]`);
    try {
      await boardTile(page, parent.id);
      await expect(opener).toBeAttached({ timeout: 30_000 });
    } catch (error) {
      await info.attach("state-picker-board-requests", {
        body: JSON.stringify(boardRequests, null, 2),
        contentType: "application/json",
      });
      throw error;
    }
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    const stateRow = detail.locator("[data-card-state-row]");
    const picker = stateRow.getByRole("combobox");
    for (const label of ["Backlog", "Waiting on you"] as const) {
      await picker.selectOption({ label });
      // The pick stays off until the move is made and the card read again.
      await expect(stateRow.locator("select[disabled]")).toHaveCount(0);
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
  test("at phone, iPad and desktop widths: a one-line header, no sub-card on the board, and the next column peeking in on a phone", async ({
    page,
  }, info) => {
    const { parent, kids, grandchild } = family(info);
    await page.goto(KANBAN_URL);
    for (const width of [320, 375, 390, 768, 1280]) {
      await page.setViewportSize({ width, height: 900 });
      const header = page.locator("[data-board-header-row]");
      await expect(header).toBeVisible({ timeout: 30_000 });
      const shape = await header.evaluate((row) => {
        const probe = document.createElement("span");
        probe.style.cssText =
          "position:absolute;height:var(--touch-target);width:0";
        row.append(probe);
        const target = probe.getBoundingClientRect().height;
        probe.remove();
        const tops = new Set(
          [...row.querySelectorAll("button, h1")].map((e) =>
            Math.round(e.getBoundingClientRect().top / 4),
          ),
        );
        return {
          height: row.getBoundingClientRect().height,
          target,
          lines: tops.size,
          text: row.textContent,
        };
      });
      const said = JSON.stringify({ width, ...shape });
      // One line: every control on it, none wrapped below.
      expect(shape.height, said).toBeLessThanOrEqual(
        Math.max(shape.target, 44) + 4,
      );
      expect(shape.text, said).not.toMatch(/hidden/i);
      await expect(await tileOf(page, parent.id)).toHaveCount(1);
      await noSubCardsOnBoard(page, [...kids, grandchild]);
      // A phone shows most of one column and the edge of the next.
      if (width < 448) {
        const share = await page
          .locator("[data-column-strip]")
          .evaluate((strip) => {
            const column = strip.querySelector("section[data-column]");
            const w = strip.getBoundingClientRect().width;
            return column === null
              ? 0
              : column.getBoundingClientRect().width / w;
          });
        expect(share, JSON.stringify({ width, share })).toBeGreaterThan(0.7);
        expect(share, JSON.stringify({ width, share })).toBeLessThan(0.85);
      }
      await noSideScroll(page);
      await shot(page, info, `board-width-${width}`);
    }
  });
  test("a closed card with a one-line title and one mark is compact, and its data arrow keeps a finger-sized target", async ({
    page,
  }, info) => {
    // A short title with no stamp, so it is one line at every width; the
    // stamped key keeps the card this test's own.
    const key = `e2e-compact-${ownStamp(info)}`.toLowerCase();
    const made = workWrite("hylla_card_create", {
      card_id: key,
      author: "orchestrator",
      column: "backlog",
      title: "Short card",
      body: "A compact card made by board-nesting.spec.ts.",
    }) as { node_id: string };
    workWrite("hylla_question_ask", {
      card_id: key,
      author: "orchestrator",
      title: "Which size?",
      body: "Is this card small enough?",
    });
    await page.goto(KANBAN_URL);
    const tile = await tileOf(page, made.node_id);
    await expect(tile).toBeVisible({ timeout: 30_000 });
    await expect(tile.locator("[data-open-questions]")).toHaveText("1 open");
    // Centred in its column, so the points round the arrow fall inside the
    // column's scroll box and not under its edge.
    await tile.evaluate((t) => t.scrollIntoView({ block: "center" }));
    const seen = await tile.evaluate((t) => {
      const title = t.querySelector("[data-board-card-id] span span");
      const toggle = t.querySelector("[data-card-data-toggle]");
      if (title === null || toggle === null) return null;
      const lines =
        title.getBoundingClientRect().height /
        parseFloat(getComputedStyle(title).lineHeight);
      const box = toggle.getBoundingClientRect();
      const x = box.left + box.width / 2;
      const y = box.top + box.height / 2;
      // A pseudo-element's box is not in any rect: ask what each point hits.
      const hits = [
        [x - 20, y],
        [x + 20, y],
        [x, y - 20],
        [x, y + 20],
      ].map(([px, py]) => {
        const hit = document.elementFromPoint(px, py);
        return hit !== null && toggle.contains(hit)
          ? "toggle"
          : (hit?.outerHTML.slice(0, 120) ?? "nothing");
      });
      return {
        height: t.getBoundingClientRect().height,
        lines: Math.round(lines),
        hits,
      };
    });
    const said = JSON.stringify({ project: info.project.name, seen });
    expect(seen, said).not.toBeNull();
    expect(seen?.lines, said).toBe(1);
    expect(seen?.height, said).toBeLessThanOrEqual(84);
    expect(seen?.hits, said).toEqual(["toggle", "toggle", "toggle", "toggle"]);
    await noSideScroll(page);
    await shot(page, info, "compact-card");
  });
  test("the narrowest cards stay on screen: long title, longest kind and question at 320 and 375", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { parent } = family(
      info,
      "A parent whose long title has to wrap on a phone without widening anything",
    );
    // The parent, on the board, asks a question and has the longest shipped
    // kind; its sub-cards are not on the board.
    workWrite("hylla_question_ask", {
      card_id: parent.key,
      author: "orchestrator",
      title: "Which release?",
      body: "Which release does this plan cover?",
    });
    workWrite("hylla_card_style", {
      card_key: parent.key,
      author: "orchestrator",
      kind: "attention",
    });
    for (const width of [320, 375]) {
      await page.setViewportSize({ width, height: 700 });
      await page.goto(KANBAN_URL);
      const tile = await tileOf(page, parent.id);
      await expect(tile).toBeVisible({ timeout: 30_000 });
      await tile.scrollIntoViewIfNeeded();
      await expect(tile.locator("[data-card-kind-colour]")).toHaveText(
        "Attention",
      );
      await expect(tile.locator("[data-open-questions]")).toHaveText("1 open");
      await expect(await subCardsIn(tile)).toHaveText("3");
      // Nothing in the tile, its details open, reaches past its column; the
      // bubble sits out over the corner inside the column's padding.
      const seen = await tile.evaluate((t) => {
        const column = (
          t.closest("[data-column]") as HTMLElement
        ).getBoundingClientRect();
        const outside = [...t.querySelectorAll<HTMLElement>("*")]
          .filter((e) => !e.classList.contains("sr-only"))
          .filter((e) => {
            const r = e.getBoundingClientRect();
            return (
              r.width > 0 &&
              (r.left < column.left - 0.5 || r.right > column.right + 0.5)
            );
          })
          .map((e) => e.outerHTML.slice(0, 160));
        const cut = [
          ...t.querySelectorAll<HTMLElement>(
            "[data-open-questions], [data-card-kind-colour]",
          ),
        ]
          .filter((e) => e.scrollWidth > e.clientWidth)
          .map((e) => e.textContent);
        return { outside, cut };
      });
      expect(seen, JSON.stringify({ width, seen })).toEqual({
        outside: [],
        cut: [],
      });
      await noSideScroll(page);
      await shot(page, info, `narrowest-${width}`);
    }
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
  test("never on the board: the parent's details count them, and each opened card lists only its own direct sub-cards", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { parent, kids, kidTitles, grandchild, grandTitle } = family(info);
    await page.goto(KANBAN_URL);
    const tile = await tileOf(page, parent.id);
    await expect(tile).toBeVisible({ timeout: 30_000 });
    await tile.scrollIntoViewIfNeeded();
    // Nothing of the sub-cards in or on the parent's tile, and none of them,
    // nor the sub-card's own, anywhere on the board.
    await expect(tile.locator("[data-sub-card-id]")).toHaveCount(0);
    await expect(tile).not.toContainText("Sub-cards");
    await expect(
      page.locator(`[data-board-card-id="${parent.id}"]`),
    ).not.toHaveAccessibleName(/sub-card/);
    await noSubCardsOnBoard(page, [...kids, grandchild]);
    // Column counts name the tiles in that column: no sub-card is counted.
    for (const column of ["backlog", "ready", "done"]) {
      // A long column draws only what is near view; scrolled to its end, it
      // draws every tile it holds.
      await wholeColumnDrawn(page, column);
      await expect
        .poll(async () => {
          const count = Number(
            await page.getByTestId(`kanban-count-${column}`).textContent(),
          );
          // A run's step cards are tiles too, and the count names them.
          const tiles = await page
            .locator(
              `[data-column="${column}"] :is([data-board-card-id], [data-step-key])`,
            )
            .count();
          return count - tiles;
        })
        .toBe(0);
    }
    await noSideScroll(page);
    await shot(page, info, "e2e-no-sub-cards");
    // The parent's details count its three direct sub-cards, not the one
    // under a sub-card.
    await expect(await subCardsIn(tile)).toHaveText("3");
    await shot(page, info, "e2e-sub-card-count");
    const scan = await new AxeBuilder({ page })
      .include("[data-column-strip]")
      .analyze();
    expect(scan.violations).toEqual([]);

    // The opened parent lists its direct sub-cards only.
    await page.locator(`[data-board-card-id="${parent.id}"]`).click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    const tree = detail.getByRole("list", {
      name: `Sub-cards of ${parent.title}`,
    });
    await expect(tree).toBeVisible();
    for (const id of kids)
      await expect(tree.locator(`[data-sub-card-id="${id}"]`)).toBeVisible();
    await expect(detail.locator("[data-sub-card-id]")).toHaveCount(3);
    await expect(
      detail.locator(`[data-sub-card-id="${grandchild}"]`),
    ).toHaveCount(0);
    await shot(page, info, "e2e-tree");

    // A sub-card opened from that list shows its own sub-card, and only it.
    await tree.locator(`[data-sub-card-id="${kids[1]}"]`).click();
    await expect(detail.locator('[data-slot="card-title"]')).toContainText(
      kidTitles[1],
    );
    await openCardHeader(detail);
    await expect(
      detail.locator('[data-slot="card-description"]'),
    ).toContainText(`under “${parent.title}”`);
    const own = detail.getByRole("list", {
      name: `Sub-cards of ${kidTitles[1]}`,
    });
    await expect(
      own.locator(`[data-sub-card-id="${grandchild}"]`),
    ).toBeVisible();
    await expect(detail.locator("[data-sub-card-id]")).toHaveCount(1);
    await shot(page, info, "e2e-sub-card-opened");

    // And that one, opened, has none.
    await own.locator(`[data-sub-card-id="${grandchild}"]`).click();
    await expect(detail.locator('[data-slot="card-title"]')).toContainText(
      grandTitle,
    );
    await expect(detail.getByTestId("kanban-card-sub-cards")).toHaveCount(0);

    // Back walks up the cards opened, then to the board, which still draws
    // no sub-card.
    await page.getByTestId("kanban-card-back").click();
    await expect(detail.locator('[data-slot="card-title"]')).toContainText(
      kidTitles[1],
    );
    await page.getByTestId("kanban-card-back").click();
    await expect(detail.locator('[data-slot="card-title"]')).toContainText(
      parent.title,
    );
    await page.getByTestId("kanban-card-back").click();
    await expect(tile).toBeVisible();
    await noSubCardsOnBoard(page, [...kids, grandchild]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("the search shows a sub-card at any depth, by its title or a comment, with the card it sits under, and none once the words go", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { parent, kids, kidKeys, kidTitles, grandchild, grandTitle } =
      family(info);
    // A word no title holds, in a comment on a direct sub-card.
    const word = `kingfisher${Date.now().toString(36)}`;
    workWrite("hylla_card_comment", {
      card_key: kidKeys[2],
      author: "orchestrator",
      body: `Seen a ${word} by the river.`,
    });
    await page.goto(KANBAN_URL);
    await expect(await tileOf(page, parent.id)).toBeVisible({
      timeout: 30_000,
    });
    await page.getByTestId("kanban-search-open").click();
    const search = page.getByRole("searchbox", { name: "Search cards" });
    const shown = page.getByTestId("kanban-shown");

    // Two deep, by its own title: in its column, saying the card above it.
    await search.fill(`${grandTitle} `);
    await expect(shown).toHaveAttribute("aria-busy", "false");
    const grand = await tileOf(page, grandchild);
    await expect(onBoard(page, grandchild)).toBeVisible();
    await expect(
      page.locator(
        `[data-column="ready"] [data-board-card-id="${grandchild}"]`,
      ),
    ).toHaveCount(1);
    await expect(grand.locator("[data-within]")).toHaveText(
      `in: ${kidTitles[1]}`,
    );
    await expect(onBoard(page, grandchild)).toHaveAccessibleName(
      new RegExp(
        `, in: ${kidTitles[1].replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`,
      ),
    );
    // The title keeps the tile's whole width; the place sits with the marks.
    const widths = await grand.evaluate((t) => ({
      tile: t.getBoundingClientRect().width,
      title: (
        t.querySelector("[data-board-card-id]") as HTMLElement
      ).getBoundingClientRect().width,
    }));
    expect(widths.title, JSON.stringify(widths)).toBeGreaterThan(
      widths.tile - 16,
    );
    await noSideScroll(page);
    await shot(page, info, "e2e-search-sub-card");

    // Found only in a comment, by the board search: both marks.
    await search.fill(word);
    await expect(shown).toHaveAttribute("aria-busy", "false");
    const kid = await tileOf(page, kids[2]);
    await expect(kid.locator('[data-match-mark="comment"]')).toHaveText(
      "In a comment",
    );
    await expect(kid.locator("[data-within]")).toHaveText(
      `in: ${parent.title}`,
    );
    await expect(shown).toHaveText(/^1 of \d+ cards$/);
    const scan = await new AxeBuilder({ page })
      .include("[data-column-strip]")
      .analyze();
    expect(scan.violations).toEqual([]);

    // Tapped, it opens.
    await onBoard(page, kids[2]).click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail.locator('[data-slot="card-title"]')).toContainText(
      kidTitles[2],
    );
    await page.getByTestId("kanban-card-back").click();

    // No words: no sub-card on the board.
    await search.fill("");
    await expect(await tileOf(page, parent.id)).toBeVisible();
    await noSubCardsOnBoard(page, [...kids, grandchild]);
    await expect(page.locator("[data-column-strip] [data-within]")).toHaveCount(
      0,
    );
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
    const button = await boardTile(page, loose.id);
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
    // Off the board now: only its parent's details count it, and only its
    // parent's opened card lists it.
    await expect(onBoard(page, loose.id)).toHaveCount(0, { timeout: 30_000 });
    await noSubCardsOnBoard(page);
    const parentTile = await tileOf(page, parent.id);
    await parentTile.scrollIntoViewIfNeeded();
    await expect(await subCardsIn(parentTile)).toHaveText("1");
    await shot(page, info, "e2e-attached");

    await page.locator(`[data-board-card-id="${parent.id}"]`).click();
    await expect(detail).toBeVisible();
    await detail.locator(`[data-sub-card-id="${loose.id}"]`).click();
    await expect(detail.locator('[data-slot="card-title"]')).toContainText(
      loose.title,
    );
    await pickCardAction(page, detail, `Take out from under “${parent.title}”`);
    await expect(page.getByTestId("kanban-answer-status")).toHaveText(
      `Taken out from under “${parent.title}”.`,
    );
    // Back to the parent, which no longer lists it, then to the board, which
    // draws it again as a card of its own.
    await page.getByTestId("kanban-card-back").click();
    await expect(detail.locator('[data-slot="card-title"]')).toContainText(
      parent.title,
    );
    await expect(
      detail.locator(`[data-sub-card-id="${loose.id}"]`),
    ).toHaveCount(0, { timeout: 30_000 });
    await page.getByTestId("kanban-card-back").click();
    await expect(button).toBeVisible({ timeout: 30_000 });
    await expect(button).not.toHaveAttribute("aria-label", /, under /);
    await expect(await subCardsIn(parentTile)).toHaveCount(0);
    await shot(page, info, "e2e-detached");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a card's details say its sub-card count in plain words, and a card with none says nothing of them", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { parent } = family(info);
    const lone = ownCard(info, "nest-lone", {
      column: "ready",
      title: "A card under none with none under it",
      body: "A card made by board-nesting.spec.ts.",
    });
    await page.goto(KANBAN_URL);
    const tile = await tileOf(page, parent.id);
    await expect(tile).toBeVisible({ timeout: 30_000 });
    await tile.scrollIntoViewIfNeeded();
    // Closed until asked for.
    await expect(tile.locator("[data-card-data]")).toHaveCount(0);
    const details = await detailsOf(tile);
    // One row, its name then its number: no pill, no list, no names.
    await expect(details.locator("dt", { hasText: "Sub-cards" })).toHaveCount(
      1,
    );
    await expect(details.locator("[data-card-data-sub-cards]")).toHaveText("3");
    await expect(details.locator("[data-slot=badge]")).toHaveCount(0);
    await expect(details.locator("li")).toHaveCount(0);
    await noSideScroll(page);
    await shot(page, info, "e2e-details");
    const loneTile = await tileOf(page, lone.id);
    await loneTile.scrollIntoViewIfNeeded();
    const none = await detailsOf(loneTile);
    await expect(none).not.toContainText("Sub-cards");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a sub-card row's state chip opens the list's one Move to window: a choice moves only that sub-card, Escape moves nothing, and focus goes back to the chip", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const parent = ownCard(info, "row-move-parent", {
      column: "backlog",
      title: "Row move parent",
      body: "A parent made by board-nesting.spec.ts.",
    });
    const stamp = ownStamp(info);
    const kids = ["First row sub-card", "Second row sub-card"].map(
      (words, i) => {
        const key = `e2e-row-move-kid${i}-${stamp}`.toLowerCase();
        const title = `${words} ${stamp}`;
        const made = workWrite("hylla_card_create", {
          card_id: key,
          author: "orchestrator",
          column: "ready",
          title,
          body: "A sub-card made by board-nesting.spec.ts.",
          parent_card_id: parent.key,
        }) as { node_id: string };
        return { key, id: made.node_id, title };
      },
    );
    /** The column a card is in, as the board itself holds it. */
    const columnOf = (key: string) =>
      (workWrite("hylla_card_get", { card_id: key }) as { column?: string })
        .column;
    const literal = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    await page.goto(KANBAN_URL);
    await (await boardTile(page, parent.id)).click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    const rowOf = (id: string) => detail.locator(`[data-sub-card-row="${id}"]`);
    const chipOf = (kid: { id: string; title: string }, label?: string) =>
      rowOf(kid.id).getByRole(
        "button",
        label === undefined
          ? {
              name: new RegExp(
                `^State of ${literal(kid.title)}: .+\\. Change$`,
              ),
            }
          : { name: `State of ${kid.title}: ${label}. Change`, exact: true },
      );
    const moveTo = page.getByTestId("kanban-sub-card-move-to");
    const choice = (column: string) =>
      moveTo.locator(`[data-move-column="${column}"]`);
    await expect(rowOf(kids[0].id)).toBeVisible();
    await expect(rowOf(kids[1].id)).toBeVisible();
    // Closed, the opened card draws its own select and no other: the rows
    // share one window that exists only while it is open.
    await expect(moveTo).toHaveCount(0);
    await expect(detail.locator("select")).toHaveCount(1);

    // Pressed, the first row's chip opens the window for that sub-card, its
    // own column ticked and not offered.
    const first = chipOf(kids[0]);
    await first.click();
    await expect(moveTo).toBeVisible();
    await expect(moveTo).toHaveAccessibleName(`Move “${kids[0].title}” to`);
    await expect(choice("ready")).toBeDisabled();
    await expect(choice("ready")).toHaveAttribute("aria-current", "true");
    await expect(choice("done")).toBeEnabled();
    const ready = (await choice("ready").innerText()).trim();
    const done = (await choice("done").innerText()).trim();
    // Read by its attribute: an open window hides what is behind it from
    // role queries.
    await expect(
      rowOf(kids[0].id).locator("[data-state-chip]"),
    ).toHaveAttribute(
      "aria-label",
      `State of ${kids[0].title}: ${ready}. Change`,
    );
    await expect(moveTo).toContainText(`It is in ${ready} now.`);
    await picture(page, info, "sub-row-move-to");

    // A choice closes it, moves that sub-card alone, and puts focus back on
    // its chip, which names the new column.
    await choice("done").click();
    await expect(moveTo).toBeHidden();
    const moved = chipOf(kids[0], done);
    await expect(moved).toBeVisible({ timeout: 30_000 });
    await expect(moved).toBeFocused();
    await expect.poll(() => columnOf(kids[0].key)).toBe("done");
    expect(columnOf(kids[1].key)).toBe("ready");
    await expect(chipOf(kids[1], ready)).toBeVisible();
    await expect(detail.locator("select")).toHaveCount(1);

    // By keyboard: Enter on the second row's chip opens the window for it;
    // Escape closes it, nothing moves, and focus is back on that chip.
    const second = chipOf(kids[1], ready);
    await second.focus();
    await page.keyboard.press("Enter");
    await expect(moveTo).toBeVisible();
    await expect(moveTo).toHaveAccessibleName(`Move “${kids[1].title}” to`);
    await expect(choice("ready")).toBeDisabled();
    await page.keyboard.press("Escape");
    await expect(moveTo).toBeHidden();
    await expect(second).toBeFocused();
    expect(columnOf(kids[1].key)).toBe("ready");
    expect(columnOf(kids[0].key)).toBe("done");
    await expect(detail.locator("select")).toHaveCount(1);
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
    const tile = await tileOf(page, links[0].id);
    await expect(tile).toBeVisible({ timeout: 30_000 });
    // Only the chain's top is on the board.
    await noSubCardsOnBoard(
      page,
      links.slice(1).map((l) => l.id),
    );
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
    await (await boardTile(page, a.id)).click({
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
    await (await boardTile(page, kid.id)).click({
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
    // The card's history says each turn, every parent by its title, and its
    // thread says none: no comment was written on it.
    const history = await historyOf(detail);
    await expect(detail.getByTestId("kanban-thread")).toHaveCount(0);
    await expect
      .poll(async () => (await history.textContent()) ?? "", {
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
    // Off the board, and counted under P, never under Q.
    await expect(onBoard(page, kid.id)).toHaveCount(0, { timeout: 30_000 });
    await noSubCardsOnBoard(page);
    const pTile = await tileOf(page, p.id);
    await pTile.scrollIntoViewIfNeeded();
    await expect(await subCardsIn(pTile)).toHaveText("1", { timeout: 30_000 });
    const qTile = await tileOf(page, q.id);
    await qTile.scrollIntoViewIfNeeded();
    await expect(await subCardsIn(qTile)).toHaveCount(0);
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
    await (await boardTile(page, kid.id)).click({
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
    // The take-out's own whole read lands first, then the one from before it:
    // the card's history says so.
    const history = await historyOf(detail);
    await expect
      .poll(() => history.textContent(), { timeout: 30_000 })
      .toContain(`Taken out from under “${p.title}”`);
    // The board behind the open card stays drawn. Once the board has the
    // take-out, the kid is a card of its own on it again, counted under no
    // card.
    const own = onBoard(page, kid.id);
    await expect(own).toHaveCount(1, { timeout: 30_000 });
    await expect(own).not.toHaveAttribute("aria-label", /, under /);
    for (const h of held) {
      const landed = page.waitForResponse(
        (r) => r.url() === h.route.request().url(),
      );
      await h.route.fulfill({ response: h.answer });
      await landed;
    }
    // Two frames: the page has read the late answer and drawn what it chose.
    // Read once, never retried: the older read must not put the kid back
    // under P, which would take it off the board.
    await page.evaluate(
      () =>
        new Promise<void>((done) =>
          requestAnimationFrame(() => requestAnimationFrame(() => done())),
        ),
    );
    expect(await own.count()).toBe(1);
    await attach(q);
    await expect(page.getByTestId("kanban-card-actions-error")).toHaveCount(0);
    await page.unrouteAll({ behavior: "ignoreErrors" });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("at 320 wide, a card with sub-cards and its details stay inside the screen", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    await page.setViewportSize({ width: 320, height: 640 });
    const { parent, kids, grandchild } = family(
      info,
      "Averyveryverylongparenttitlewithnospacesatalltobreakon",
    );
    await page.goto(KANBAN_URL);
    const tile = await tileOf(page, parent.id);
    await expect(tile).toBeVisible({ timeout: 30_000 });
    await tile.scrollIntoViewIfNeeded();
    await noSubCardsOnBoard(page, [...kids, grandchild]);
    await expect(await subCardsIn(tile)).toHaveText("3");
    await noSideScroll(page);
    // Nothing drawn in the tile reaches past its column. The new-activity
    // dot sits out over a tile's corner by design, inside the column's own
    // padding, so the column, not the tile, is the edge.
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
