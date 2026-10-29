import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";
import { workWrite } from "../e2e/work-writes";
import { WebDriver } from "./webdriver";

const driver = process.env.HYLLA_REALAPP_WEBDRIVER;
const data = process.env.HYLLA_REALAPP_DATA_DIR;
const cli = process.env.HYLLA_REALAPP_CLI;
const shots = process.env.HYLLA_REALAPP_SHOTS;

for (const blank of [false, true]) {
  it.skipIf(!driver || !data || !cli)(
    `an edited automatic question uses the current card over native IPC${blank ? " with a blank body" : ""}`,
    async () => {
      const previousWork = process.env.HYLLA_WORK_DB;
      const previousCli = process.env.HYLLA_E2E_HYLLA_BIN;
      process.env.HYLLA_WORK_DB = path.join(data as string, "work.db");
      process.env.HYLLA_E2E_HYLLA_BIN = cli;
      const stamp = Date.now().toString(36);
      const title = `Current native choice ${stamp}`;
      const body = blank ? "" : "The current native question appears once.";
      const questionBody = blank ? title : body;
      let session: WebDriver | undefined;
      try {
        const card = workWrite("hylla_card_create", {
          card_id: `native-edited-question-${stamp}`,
          author: "realapp-orchestrator",
          column: "waiting_on_human",
          title: `Previous native choice ${stamp}`,
          body: "The previous native question.",
        }) as { node_id: string };
        const wd = await WebDriver.open(driver as string);
        session = wd;
        const before = await wd.invoke("hylla_kanban_board");
        expect("ok" in before, JSON.stringify(before)).toBe(true);
        const board = (
          before as {
            ok: {
              free_cards: {
                id: string;
                version: string;
                questions: { id: string }[];
              }[];
            };
          }
        ).ok;
        const original = board.free_cards.find(
          (item) => item.id === card.node_id,
        );
        expect(original?.questions).toHaveLength(1);
        const edit = await wd.invoke("hylla_card_edit", {
          request: {
            card_id: card.node_id,
            card_version: original?.version,
            title,
            body,
          },
        });
        expect("ok" in edit, JSON.stringify(edit)).toBe(true);
        const projected = await wd.invoke("hylla_kanban_board");
        expect("ok" in projected, JSON.stringify(projected)).toBe(true);
        const current = (
          projected as {
            ok: {
              free_cards: {
                id: string;
                questions: { title: string; body: string }[];
              }[];
            };
          }
        ).ok.free_cards.find((item) => item.id === card.node_id);
        expect(current?.questions).toHaveLength(1);
        expect(current?.questions[0]).toMatchObject({
          title,
          body: questionBody,
        });
        const single = await wd.invoke("hylla_kanban_card", {
          cardId: card.node_id,
        });
        expect("ok" in single, JSON.stringify(single)).toBe(true);
        expect(
          (single as { ok: { free_card: { questions: unknown[] } } }).ok
            .free_card.questions,
        ).toEqual(current?.questions);
        const boardTab = await wd.hyllaTab("Board");
        if ((await wd.find("[data-board-page]")) === null)
          await wd.click(boardTab);
        await wd.until("the board page", () => wd.find("[data-board-page]"));
        await wd.until(
          "the board list rather than an earlier open card",
          async () => {
            const back = await wd.find('[data-testid="kanban-card-back"]');
            if (back === null) return true;
            await wd.click(back);
            return null;
          },
        );
        const opener = await wd
          .until("the edited fixture card", () =>
            wd.find(`[data-board-card-id="${card.node_id}"]`),
          )
          .catch(async (error: unknown) => {
            const state = await wd.run(`return {
            board: !!document.querySelector('[data-board-page]'),
            columns: [...document.querySelectorAll('section[data-column]')].map(e => e.getAttribute('data-column')),
            cards: [...document.querySelectorAll('[data-board-card-id]')].map(e => e.getAttribute('data-board-card-id')),
            text: document.body.innerText
          };`);
            if (shots) {
              mkdirSync(shots, { recursive: true });
              writeFileSync(
                path.join(
                  shots,
                  `missing-card-${blank ? "blank" : "body"}.png`,
                ),
                await wd.screenshot(),
              );
            }
            throw new Error(
              `${String(error)}; native page state: ${JSON.stringify(state)}`,
            );
          });
        await wd.click(opener);
        await wd.until("the edited card detail", () =>
          wd.find('[data-testid="kanban-card-detail"]'),
        );
        if (!blank) {
          await wd.until("the card details open", async () => {
            const expanded = await wd.find('button[aria-label="Hide details"]');
            if (expanded !== null) return true;
            const details = await wd.find('button[aria-label="Show details"]');
            if (details !== null) await wd.click(details);
            return null;
          });
        }
        const shown = await wd.until("current card words once", async () => {
          const result = await wd.run<{
            bodyCount: number;
            titleCount: number;
            text: string;
          }>(
            `const detail = document.querySelector('[data-testid="kanban-card-detail"]');
         const nodes = [...detail.querySelectorAll('*')].filter((e) => e.children.length === 0 && e.getClientRects().length > 0 && getComputedStyle(e).visibility !== 'hidden');
         return { bodyCount: nodes.filter((e) => e.textContent === arguments[0]).length,
           titleCount: nodes.filter((e) => e.textContent === arguments[1]).length, text: detail.textContent };`,
            body,
            title,
          );
          return (blank || result.bodyCount === 1) && result.titleCount === 1
            ? result
            : null;
        });
        expect(shown.text).not.toContain("The previous native question.");
        expect(shown.text).not.toContain("Full question");
        await wd.until("the card detail fully drawn", () =>
          wd.run(`const detail = document.querySelector('[data-testid="kanban-card-detail"]');
            if (!detail || document.getAnimations().some(a => a.playState === 'running')) return null;
            for (let node = detail; node; node = node.parentElement) {
              const style = getComputedStyle(node);
              if (Number(style.opacity) !== 1 || style.visibility !== 'visible') return null;
            }
            return true;`),
        );
        if (shots) {
          mkdirSync(shots, { recursive: true });
          writeFileSync(
            path.join(
              shots,
              `edited-question-native-${blank ? "blank" : "body"}.png`,
            ),
            await wd.screenshot(),
          );
        }
        workWrite("hylla_question_answer", {
          question_id: original?.questions[0].id,
          author: "reviewer",
          body: "Yes to the original choice.",
        });
        const latest = await wd.invoke("hylla_kanban_card", {
          cardId: card.node_id,
        });
        expect("ok" in latest, JSON.stringify(latest)).toBe(true);
        const answeredVersion = (
          latest as { ok: { free_card: { version: string } } }
        ).ok.free_card.version;
        const laterEdit = await wd.invoke("hylla_card_edit", {
          request: {
            card_id: card.node_id,
            card_version: answeredVersion,
            title: `Later native choice ${stamp}`,
            body: "Later native text",
          },
        });
        expect("ok" in laterEdit, JSON.stringify(laterEdit)).toBe(true);
        const answered = await wd.invoke("hylla_kanban_card", {
          cardId: card.node_id,
        });
        expect("ok" in answered, JSON.stringify(answered)).toBe(true);
        const stored = (
          answered as {
            ok: {
              free_card: {
                questions: {
                  title: string;
                  body: string;
                  answers: unknown[];
                }[];
              };
            };
          }
        ).ok.free_card.questions[0];
        expect(stored.title).toBe(title);
        expect(stored.body).toBe(questionBody);
        expect(stored.answers).toHaveLength(1);
      } finally {
        if (previousWork === undefined) delete process.env.HYLLA_WORK_DB;
        else process.env.HYLLA_WORK_DB = previousWork;
        if (previousCli === undefined) delete process.env.HYLLA_E2E_HYLLA_BIN;
        else process.env.HYLLA_E2E_HYLLA_BIN = previousCli;
        await session?.close();
      }
    },
    120_000,
  );
}
