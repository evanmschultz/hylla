import { BACKEND_URL } from "./backend";
import { ownStamp, showOnlyColumn } from "./board-own-column";
import { collectBrowserErrors } from "./console-collectors";
import { framePhoneShell } from "./fake-keyboard";
import { expect, type Page, test } from "./protocol-capture";

/**
 * A HOLD ON THE BOARD IS A PRESS, NEVER A SELECTION (DL-576). On the phone a
 * long press just off a card, on the empty part of a column, selected the
 * column's title and opened the system's Copy / Look Up / Translate menu. The
 * board's strip, its column titles and its column bodies are what a person
 * presses and drags, so nothing in them selects and no callout opens; a card,
 * once open, is read, so its text still selects.
 *
 * A browser has no long-press and no callout menu: those are seen on the
 * simulator. This reads what decides them, under the phone entry's own
 * stylesheet (`src/mobile/phoneSelect.css`), loaded as `phone-select-copy`
 * loads it.
 */

async function loadPhoneSelect(page: Page): Promise<void> {
  await page.addScriptTag({
    type: "module",
    content: [
      'import "/src/mobile/phoneInputs.css";',
      'import "/src/mobile/phoneSelect.css";',
      'document.documentElement.setAttribute("data-phone-entry", "");',
    ].join("\n"),
  });
  await framePhoneShell(page);
  await expect(page.locator("html")).toHaveAttribute("data-phone-entry", "");
}

interface Hold {
  /** What a long press there would select: `none` or `text`. */
  select: string;
  /** The callout a long press there would open, where the engine knows it. */
  callout: string;
  /** The element under the point, to name it in a failure. */
  under: string;
}

/**
 * What a long press at `(x, y)` meets. `auto` takes the parent's answer, and
 * engines differ on whether the computed value already says so.
 */
function holdAt(page: Page, x: number, y: number): Promise<Hold> {
  return page.evaluate(
    ({ x, y }) => {
      const el = document.elementFromPoint(x, y);
      if (el === null) throw new Error(`nothing at ${x},${y}`);
      let select = "text";
      for (let at: Element | null = el; at !== null; at = at.parentElement) {
        const cs = getComputedStyle(at);
        const v =
          cs.getPropertyValue("-webkit-user-select") ||
          cs.getPropertyValue("user-select");
        if (v !== "" && v !== "auto") {
          select = v;
          break;
        }
      }
      const callout = getComputedStyle(el).getPropertyValue(
        "-webkit-touch-callout",
      );
      const tag = el.tagName.toLowerCase();
      const marks = [...el.attributes]
        .filter((a) => a.name.startsWith("data-"))
        .map((a) => a.name)
        .join(" ");
      return { select, callout, under: `<${tag} ${marks}>` };
    },
    { x, y },
  );
}

/** Every visible text in the board strip that a long press would select. */
function selectableInStrip(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const strip = document.querySelector("[data-column-strip]");
    if (strip === null) throw new Error("no board strip");
    const out: string[] = [];
    const walker = document.createTreeWalker(strip, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
      const text = (n.textContent ?? "").trim();
      const el = n.parentElement;
      if (text === "" || el === null) continue;
      if (!el.checkVisibility({ visibilityProperty: true })) continue;
      let v = "text";
      for (let at: Element | null = el; at !== null; at = at.parentElement) {
        const cs = getComputedStyle(at);
        const s =
          cs.getPropertyValue("-webkit-user-select") ||
          cs.getPropertyValue("user-select");
        if (s !== "" && s !== "auto") {
          v = s;
          break;
        }
      }
      if (v !== "none") out.push(`<${el.tagName.toLowerCase()}> ${text}`);
    }
    return out;
  });
}

test.describe("phone: a hold on the board selects nothing (live devserver)", () => {
  test("the strip, a column's title and its empty body select nothing; an open card's text still selects", async ({
    page,
  }, testInfo) => {
    test.setTimeout(90_000);
    const errors = collectBrowserErrors(page);
    const stamp = ownStamp(testInfo);
    const home = `e2e-hold-${stamp}`.toLowerCase();
    const words = `The card's own words ${stamp}.`;
    const added = await page.request.post(`${BACKEND_URL}/board_column`, {
      data: { op: "add", name: home, label: home },
    });
    expect(added.ok(), `add ${home}: ${added.status()}`).toBe(true);
    let cardId: string | null = null;
    try {
      const made = await page.request.post(`${BACKEND_URL}/card_create`, {
        data: {
          key: `e2e-hold-${stamp}`,
          title: `Hold ${stamp}`,
          body: words,
          column: home,
          to: ["orchestrator"],
        },
      });
      expect(made.ok(), `create: ${await made.text()}`).toBe(true);
      cardId = ((await made.json()) as { node_id: string }).node_id;

      await page.goto("/kanban.html");
      const column = page.locator(`section[data-column="${home}"]`);
      await expect(column.locator("[data-board-card-id]")).toHaveCount(1, {
        timeout: 30_000,
      });
      await showOnlyColumn(page, home);
      await loadPhoneSelect(page);

      // The column's title, and the empty part of its body below the card:
      // where the hold that selected landed.
      const title = await column.locator("[data-column-label]").boundingBox();
      const card = await column.locator("[data-board-card-id]").boundingBox();
      const body = await column.boundingBox();
      if (title === null || card === null || body === null)
        throw new Error("the column is not drawn");
      // Just off the card: under it, and beside it in the column's padding.
      // The open finder pushes the column down, so its body can run past the
      // screen's bottom; the point under the card is in the part on screen.
      const viewport = page.viewportSize();
      if (viewport === null) throw new Error("no viewport");
      const cardEnd = card.y + card.height;
      const bodyEnd = Math.min(body.y + body.height, viewport.height);
      expect(bodyEnd, "the column has room below its card").toBeGreaterThan(
        cardEnd + 4,
      );
      const under = { x: body.x + body.width / 2, y: (cardEnd + bodyEnd) / 2 };
      expect(
        await column.evaluate(
          (c, { x, y }) => c.contains(document.elementFromPoint(x, y)),
          under,
        ),
        "the point under the card is in the column",
      ).toBe(true);
      const spots = {
        title: await holdAt(page, title.x + 4, title.y + title.height / 2),
        under: await holdAt(page, under.x, under.y),
        beside: await holdAt(page, body.x + 3, card.y + card.height / 2),
      };
      // Only the phone's WebKit knows the callout; a desktop engine drops the
      // property, so there `phoneSelect.test.ts` reads the rule instead.
      const knowsCallout = await page.evaluate(() =>
        CSS.supports("-webkit-touch-callout", "none"),
      );
      if (!knowsCallout)
        testInfo.annotations.push({
          type: "not read here",
          description: "this engine has no -webkit-touch-callout",
        });
      for (const [where, hold] of Object.entries(spots)) {
        expect(hold.select, `${where}: ${hold.under} selects`).toBe("none");
        if (knowsCallout)
          expect(hold.callout, `${where}: ${hold.under} callout`).toBe("none");
      }
      expect(
        await selectableInStrip(page),
        "no text in the strip selects",
      ).toEqual([]);
      await page.screenshot({
        path: testInfo.outputPath(`board-hold-${testInfo.project.name}.png`),
      });

      // Open, the card is read: its own words still select.
      await column.locator("[data-board-card-id]").click();
      const detail = page.getByTestId("kanban-card-detail");
      const own = detail.getByText(words);
      await expect(own).toBeVisible();
      const at = await own.boundingBox();
      if (at === null) throw new Error("the card's words are not drawn");
      const read = await holdAt(page, at.x + 4, at.y + at.height / 2);
      expect(read.select, `the card's words: ${read.under}`).toBe("text");
      expect(errors, errors.join("\n")).toHaveLength(0);
    } finally {
      await page.evaluate(
        async ({ backend, cardId, home }) => {
          const clientModule = "/src/lib/hylla/client.ts";
          const mod = await import(clientModule);
          const client = mod.createHyllaClient({
            transport: { kind: "http", baseUrl: backend },
          });
          type Card = {
            id: string;
            version: string;
            comments: { id: string }[];
          };
          const board = await client.kanbanBoard();
          const card = (board.free_cards as Card[]).find(
            (x) => x.id === cardId,
          );
          if (card)
            await client.kanbanCardDelete(
              card.id,
              card.version,
              card.comments.map((x) => x.id),
            );
          await client.boardColumnChange({ op: "remove", name: home });
        },
        { backend: BACKEND_URL, cardId, home },
      );
    }
  });
});
