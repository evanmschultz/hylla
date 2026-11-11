import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";
import { settingsSet, workWrite } from "../e2e/work-writes";
import { WebDriver } from "./webdriver";

const driver = process.env.HYLLA_REALAPP_WEBDRIVER;
const data = process.env.HYLLA_REALAPP_DATA_DIR;
const cli = process.env.HYLLA_REALAPP_CLI;
const shots = process.env.HYLLA_REALAPP_SHOTS;
const ORCH = "realapp-orchestrator";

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
        settingsSet("board.recipients", { default: [ORCH] });
        const wd = await WebDriver.open(driver as string);
        session = wd;
        const other = workWrite("hylla_card_create", {
          card_id: `native-other-author-${stamp}`,
          author: ORCH,
          column: "ready",
          title: "Another author's words",
          body: "These words must stay.",
          to: [],
        }) as { node_id: string };
        const otherBefore = await wd.invoke("hylla_kanban_card", {
          cardId: other.node_id,
        });
        expect("ok" in otherBefore, JSON.stringify(otherBefore)).toBe(true);
        const otherVersion = (
          otherBefore as { ok: { free_card: { version: string } } }
        ).ok.free_card.version;
        const refused = await wd.invoke("hylla_card_edit", {
          request: {
            card_id: other.node_id,
            card_version: otherVersion,
            title: "Taken over",
            body: "Replaced without permission",
          },
        });
        expect("err" in refused, JSON.stringify(refused)).toBe(true);
        expect(JSON.stringify(refused)).toContain("who made this card");
        expect(
          await wd.invoke("hylla_kanban_card", { cardId: other.node_id }),
        ).toEqual(otherBefore);
        const created = await wd.invoke("hylla_card_create", {
          request: {
            key: `native-edited-question-${stamp}`,
            column: "ready",
            title: `Previous native choice ${stamp}`,
            body: "The previous native question.",
            to: [ORCH],
          },
        });
        expect("ok" in created, JSON.stringify(created)).toBe(true);
        const card = (created as { ok: { node_id: string } }).ok;
        // Entering the asking column through the agent route raises the real
        // automatic question without changing who owns the card's words.
        workWrite("hylla_card_move", {
          card_key: card.node_id.split("/").at(-1),
          author: ORCH,
          column: "waiting_on_human",
        });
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
        // The card folds its parts once its thread loads, so a Details read
        // before that may fold again. Card
        // card-detail-fold-flash-before-thread-loads-2026-11-09.
        await wd.until("the card's thread loaded", async () =>
          (await wd.run<boolean>(
            `return document.querySelector('[data-testid="kanban-card-detail"]')?.getAttribute('data-thread-loaded') === 'true';`,
          ))
            ? true
            : null,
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
          return (blank || result.bodyCount === 1) &&
            result.titleCount === 1 &&
            !result.text.includes("The previous native question.") &&
            !result.text.includes("Full question")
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
        const capture = async (state: "open" | "answered") => {
          for (const mode of ["light", "dark"]) {
            const theme = await wd.invoke("plugin:event|emit", {
              event: "hylla://prefs-changed",
              payload: { key: "theme", value: mode },
            });
            expect("ok" in theme, JSON.stringify(theme)).toBe(true);
            await wd.until(`the ${mode} theme fully drawn`, () =>
              wd.run(
                `return document.documentElement.classList.contains(arguments[0]) &&
                !document.getAnimations().some(a => a.playState === 'running') ? true : null;`,
                mode,
              ),
            );
            if (shots) {
              mkdirSync(shots, { recursive: true });
              writeFileSync(
                path.join(
                  shots,
                  `edited-question-native-${blank ? "blank" : "body"}-${state}-${mode}.png`,
                ),
                await wd.screenshot(),
              );
            }
          }
        };
        // Folded, the bar is one line (DL-607 item 1), and the title takes all
        // the room back and the controls leave; on a wide bar, at least 12rem.
        const titleRoom = await wd.run<{
          width: number;
          room: number;
          oneRow: boolean;
          available: number;
          rem: number;
        }>(`const title = document.querySelector('[data-slot="card-title"]');
          const bar = document.querySelector('[data-testid="kanban-card-bar"]');
          const back = bar.firstElementChild.getBoundingClientRect();
          const t = title.getBoundingClientRect();
          const end = title.nextElementSibling.getBoundingClientRect();
          const gap = parseFloat(getComputedStyle(bar).columnGap) || 0;
          const mid = (r) => r.top + r.height / 2;
          return { width: t.width, room: end.left - back.right - 2 * gap,
            oneRow: Math.abs(mid(back) - mid(t)) < 1 && Math.abs(mid(end) - mid(t)) < 1,
            available: bar.getBoundingClientRect().width, rem: parseFloat(getComputedStyle(document.documentElement).fontSize) };`);
        // Checked after the answered metadata so both layout regressions have a native oracle.
        await capture("open");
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
        await wd.until("the later card title and closed question", async () => {
          const state = await wd.run<{ title: string; closed: boolean }>(
            `const d = document.querySelector('[data-testid="kanban-card-detail"]');
             return { title: d?.textContent ?? '', closed: !!d?.querySelector('[data-question-open="false"]') };`,
          );
          return state.title.includes(`Later native choice ${stamp}`) &&
            state.closed
            ? true
            : null;
        });
        const question = `[data-question-id="${original?.questions[0].id}"]`;
        const entryFold = `${question} > [data-entry-head] button[data-fold-press]`;
        await wd.until("the closed question's fold control", () =>
          wd.find(entryFold),
        );
        if (
          (await wd.run<string>(
            "return document.querySelector(arguments[0]).getAttribute('aria-expanded');",
            entryFold,
          )) === "false"
        ) {
          await wd.click((await wd.find(entryFold)) as string);
        }
        // The historical question's body has its own disclosure, separate
        // from the entry fold and each reply's fold.
        const fullQuestion = await wd.run<string | null>(
          `const q = document.querySelector(arguments[0]);
           const button = [...q.querySelectorAll('button[data-fold-press]')].find((b) => {
             const ids = b.getAttribute('aria-labelledby')?.split(/\\s+/) ?? [];
             return ids.some((id) => document.getElementById(id)?.textContent?.trim() === 'Show full question');
           });
           if (!button || button.getAttribute('aria-expanded') !== 'false') return null;
           button.setAttribute('data-realapp-full-question', '');
           return '[data-realapp-full-question]';`,
          question,
        );
        if (fullQuestion !== null) {
          await wd.click(
            await wd.until("the full question disclosure", () =>
              wd.find(fullQuestion),
            ),
          );
        }
        await wd.until(
          "the pre-answer question and its reply visible",
          async () => {
            const state = await wd.run<{ text: string; answerForm: boolean }>(
              `const q = document.querySelector(arguments[0]);
             return { text: q?.innerText ?? '', answerForm: !!document.querySelector('[data-testid="kanban-answer-form"]') };`,
              question,
            );
            return state.text.includes(title) &&
              state.text.includes(questionBody) &&
              state.text.includes("Yes to the original choice.") &&
              !state.answerForm
              ? true
              : null;
          },
        );
        const metadata = await wd.run<{
          width: number;
          available: number;
          rem: number;
        }>(
          `const by = document.querySelector(arguments[0] + ' [data-entry-by]');
          const parent = by.parentElement;
          const style = getComputedStyle(parent);
          const available = parent.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
          return { width: by.getBoundingClientRect().width, available, rem: parseFloat(getComputedStyle(document.documentElement).fontSize) };`,
          question,
        );
        expect(metadata.width).toBeGreaterThanOrEqual(
          Math.min(12 * metadata.rem, metadata.available) - 1,
        );
        expect(titleRoom.oneRow, JSON.stringify(titleRoom)).toBe(true);
        expect(titleRoom.width).toBeGreaterThanOrEqual(titleRoom.room - 1);
        if (titleRoom.available >= 40 * titleRoom.rem)
          expect(titleRoom.width).toBeGreaterThanOrEqual(
            12 * titleRoom.rem - 1,
          );
        await wd.run(
          `const q = document.querySelector(arguments[0]);
          const reply = [...q.querySelectorAll('[data-entry-id]')].find(e => e.innerText.includes('Yes to the original choice.'));
          reply.scrollIntoView({ block: 'center' });`,
          question,
        );
        await wd.until("the actual reply inside the visible thread", () =>
          wd.run(
            `const q = document.querySelector(arguments[0]);
          const reply = [...q.querySelectorAll('[data-entry-id]')].find(e => e.innerText.includes('Yes to the original choice.'));
          const text = [...reply.querySelectorAll('*')].find(e => e.children.length === 0 && e.textContent === 'Yes to the original choice.');
          const r = text?.getBoundingClientRect();
          const t = document.querySelector('[data-testid="kanban-card-body"]').getBoundingClientRect();
          return r && r.height > 0 && r.top >= t.top && r.bottom <= t.bottom ? true : null;`,
            question,
          ),
        );
        await capture("answered");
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
