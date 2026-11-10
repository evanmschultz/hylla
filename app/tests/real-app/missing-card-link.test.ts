import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

const URL = process.env.HYLLA_REALAPP_WEBDRIVER;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const SOURCE = process.env.HYLLA_MISSING_LINK_SOURCE;
const DOOMED = process.env.HYLLA_MISSING_LINK_DOOMED;
const LIVE = process.env.HYLLA_MISSING_LINK_LIVE;
const COMMENT = process.env.HYLLA_MISSING_LINK_COMMENT;
const DETAIL = '[data-testid="kanban-card-detail"]';
const ENTRY = `${DETAIL} [data-entry-id="${COMMENT}"]`;
const ROW = `${ENTRY} ul[aria-label="Links in this comment"]`;

describe.skipIf(URL === undefined)(
  "a deleted card link on the real desktop",
  () => {
    let wd: WebDriver;
    beforeAll(async () => {
      for (const [name, value] of Object.entries({
        SOURCE,
        DOOMED,
        LIVE,
        COMMENT,
      })) {
        if (!value) throw new Error(`Missing disposable fixture id: ${name}`);
      }
      wd = await WebDriver.open(URL as string);
    });
    afterAll(async () => {
      await wd?.close();
    });

    async function shot(name: string): Promise<void> {
      if (!SHOTS)
        throw new Error("Declare HYLLA_REALAPP_SHOT_DIR for visual proof");
      mkdirSync(SHOTS, { recursive: true });
      writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
    }

    const shownCard = () =>
      wd.run<string | null>(
        "return document.querySelector(arguments[0])?.dataset.cardId ?? null;",
        DETAIL,
      );

    it("keeps the deleted link as words and still opens the live target", async () => {
      const read = await wd.invoke("hylla_kanban_card", { cardId: SOURCE });
      if (!("ok" in read))
        throw new Error(`Native card read failed: ${JSON.stringify(read.err)}`);
      const card = (
        read.ok as {
          free_card: {
            comments: {
              id: string;
              links: { key: string; target: unknown }[];
            }[];
          };
        }
      ).free_card;
      const comment = card.comments.find((entry) => entry.id === COMMENT);
      expect(comment?.links).toEqual([
        { key: "gone", target: { kind: "missing", id: DOOMED } },
        { key: "here", target: { kind: "card", id: LIVE } },
      ]);

      const tab = await wd.hyllaTab("Board");
      if (!(await wd.find("[data-board-page]"))) await wd.click(tab);
      await wd.click(
        await wd.until("the source card", () =>
          wd.find(`[data-board-card-id="${SOURCE}"]`),
        ),
      );
      await wd.until("the source detail", async () =>
        (await shownCard()) === SOURCE ? true : null,
      );
      const unfold = await wd.find(
        `${DETAIL} button[aria-label="Show details"]`,
      );
      if (unfold) await wd.click(unfold);
      await wd.until("the comment's link row", () => wd.find(`${ROW} li`));

      const words = await wd.run<{
        row: string;
        inline: string;
        forbidden: number;
        visible: boolean;
      }>(
        `const entry = document.querySelector(arguments[0]);
       const row = entry.querySelector('ul[aria-label="Links in this comment"] li');
       const inline = [...entry.querySelectorAll('p')]
         .find((p) => p.textContent.includes('the deleted target'));
       const interactive = 'a, button, [role="link"], [role="button"], [tabindex]:not([tabindex="-1"]), input, select, textarea';
       const r = row.getBoundingClientRect();
       const i = inline?.getBoundingClientRect();
       return { row: row.textContent.trim(), inline: inline?.textContent ?? '',
         forbidden: row.querySelectorAll(interactive).length,
         visible: r.width > 0 && r.height > 0 && !!i && i.width > 0 && i.height > 0 };`,
        ENTRY,
      );
      expect(words.row).toBe("A deleted card");
      expect(words.inline).toContain("the deleted target");
      expect(words.visible).toBe(true);
      expect(words.forbidden).toBe(0);
      expect(
        await wd.run<string>(
          "return document.querySelector(arguments[0])?.textContent.trim() ?? '';",
          `${ROW} a`,
        ),
      ).toBe("Live link target");

      // Inspect the missing words themselves, not the live anchor in the same paragraph.
      expect(
        await wd.run<boolean>(
          `const entry = document.querySelector(arguments[0]);
       const walker = document.createTreeWalker(entry, NodeFilter.SHOW_TEXT);
       let node;
       while ((node = walker.nextNode())) {
         if (!node.textContent.includes('the deleted target')) continue;
         const parent = node.parentElement;
         const bad = parent.closest('a, button, [role="link"], [role="button"], [tabindex]:not([tabindex="-1"])');
         parent.setAttribute('data-realapp-missing-words', '');
         return bad === null;
       }
       return false;`,
          ENTRY,
        ),
      ).toBe(true);
      await wd.click(
        await wd.until("the deleted row words", () =>
          wd.find(`${ROW} li span`),
        ),
      );
      await wd.click(
        await wd.until("the deleted inline words", () =>
          wd.find("[data-realapp-missing-words]"),
        ),
      );
      // A completed native read lets navigation/error work settle before the negative assertions.
      const settled = await wd.invoke("hylla_kanban_card", { cardId: SOURCE });
      expect("ok" in settled).toBe(true);
      expect(await shownCard()).toBe(SOURCE);
      expect(await wd.find('[data-testid="kanban-link-missed"]')).toBeNull();
      expect(
        await wd.find(
          `${DETAIL} [role="alert"], ${DETAIL} [data-tone="error"]`,
        ),
      ).toBeNull();
      await shot("missing-link-desktop");

      await wd.click(
        await wd.until("the live inline link", () =>
          wd.find(`${ENTRY} a[data-hylla-ref="card"]`),
        ),
      );
      await wd.until("the live target opens", async () =>
        (await shownCard()) === LIVE ? true : null,
      );
      expect(
        await wd.run<string>(
          "return document.querySelector(arguments[0]).textContent;",
          DETAIL,
        ),
      ).toContain("Live link target");
      expect(await wd.find('[data-testid="kanban-link-missed"]')).toBeNull();
      await shot("missing-link-live-target");
    }, 120_000);
  },
);
