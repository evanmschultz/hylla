import { writeFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";
import { settingsSet, workResults } from "../e2e/work-writes";
import { WebDriver } from "./webdriver";

const ORCH = "realapp-orchestrator";
const currentTitle = "Current device choice";
const currentBody = "The current device question appears once.";
const answerBody = "Yes to the original choice.";

type Question = {
  id: string;
  title: string;
  body: string;
  error?: string;
  answers: { id: string; kind: string; author: string; body: string }[];
};
type Card = {
  id: string;
  title: string;
  body: string;
  column: string;
  version: string;
  questions: Question[];
};

function successfulWrite(tool: string, args: Record<string, unknown>): unknown {
  const [result] = workResults([[tool, args]]);
  expect(result.isError, JSON.stringify(result)).not.toBe(true);
  expect(result.structuredContent, JSON.stringify(result)).toBeDefined();
  return result.structuredContent;
}

// Opt-in, as every real-app spec is: it needs the owned native harness's
// app, data dir and CLI. Without them it reports SKIP, never a pass or a fail.
const declared =
  !!process.env.HYLLA_REALAPP_DATA_DIR &&
  !!process.env.HYLLA_REALAPP_WEBDRIVER &&
  !!process.env.HYLLA_REALAPP_CLI;

it.skipIf(!declared)(
  "prepares real owned device question state",
  async () => {
    const previousWork = process.env.HYLLA_WORK_DB;
    const previousCli = process.env.HYLLA_E2E_HYLLA_BIN;
    const data = process.env.HYLLA_REALAPP_DATA_DIR;
    const driver = process.env.HYLLA_REALAPP_WEBDRIVER;
    if (!data || !driver || !process.env.HYLLA_REALAPP_CLI) {
      throw new Error("Fresh owned native runtime variables are required");
    }
    process.env.HYLLA_WORK_DB = path.join(data, "work.db");
    process.env.HYLLA_E2E_HYLLA_BIN = process.env.HYLLA_REALAPP_CLI;
    let wd: WebDriver | undefined;
    try {
      const session = await WebDriver.open(driver);
      wd = session;
      const read = async (id: string): Promise<Card> => {
        const result = await session.invoke("hylla_kanban_card", {
          cardId: id,
        });
        expect("ok" in result, JSON.stringify(result)).toBe(true);
        return (result as { ok: { free_card: Card } }).ok.free_card;
      };
      if (process.env.CARDTWICE_PHASE === "answer") {
        const id = process.env.CARDTWICE_CARD;
        if (!id) throw new Error("CARDTWICE_CARD must name the owned fixture");
        const before = await read(id);
        expect(before.questions).toHaveLength(1);
        expect(before.questions[0]).toMatchObject({
          title: currentTitle,
          body: currentBody,
          answers: [],
        });
        const questionId = before.questions[0].id;
        const answer = successfulWrite("hylla_question_answer", {
          question_id: questionId,
          author: "reviewer",
          body: answerBody,
        }) as { node_id: string };
        expect(answer).toMatchObject({
          kind: "work.answer",
          question_id: questionId,
          author: "reviewer",
        });
        expect(answer.node_id).toBeTruthy();
        const latest = await read(id);
        expect(latest.questions[0].answers).toHaveLength(1);
        expect(latest.questions[0].answers[0]).toMatchObject({
          id: answer.node_id,
          kind: "answer",
          author: "reviewer",
          body: answerBody,
        });
        const edited = await wd.invoke("hylla_card_edit", {
          request: {
            card_id: id,
            card_version: latest.version,
            title: "Later device choice",
            body: "Later device text",
          },
        });
        expect("ok" in edited, JSON.stringify(edited)).toBe(true);
        const persisted = await read(id);
        expect(persisted).toMatchObject({
          id,
          title: "Later device choice",
          body: "Later device text",
        });
        expect(persisted.questions).toHaveLength(1);
        expect(persisted.questions[0].answers).toEqual(
          latest.questions[0].answers,
        );
        expect(persisted.questions[0]).toMatchObject({
          id: questionId,
          title: currentTitle,
          body: currentBody,
        });
        expect(persisted.questions[0].error).toBeUndefined();
        console.log("ANSWERED", JSON.stringify(persisted));
      } else {
        settingsSet("board.recipients", { default: [ORCH] });
        const key = `device-choice-${Date.now()}`;
        const created = await wd.invoke("hylla_card_create", {
          request: {
            key,
            column: "ready",
            title: "Previous device choice",
            body: "The previous device question.",
            to: [ORCH],
          },
        });
        expect("ok" in created, JSON.stringify(created)).toBe(true);
        const id = (created as { ok: { node_id: string } }).ok.node_id;
        expect(id).toBeTruthy();
        const moved = successfulWrite("hylla_card_move", {
          card_key: id.split("/").at(-1),
          author: ORCH,
          column: "waiting_on_human",
        });
        expect(moved).toMatchObject({
          card_id: key,
          node_id: id,
          column: "waiting_on_human",
          actor: ORCH,
          changed: true,
        });
        const before = await read(id);
        expect(before.column).toBe("waiting_on_human");
        expect(before.questions).toHaveLength(1);
        expect(before.questions[0].answers).toEqual([]);
        const edited = await wd.invoke("hylla_card_edit", {
          request: {
            card_id: id,
            card_version: before.version,
            title: currentTitle,
            body: currentBody,
          },
        });
        expect("ok" in edited, JSON.stringify(edited)).toBe(true);
        const persisted = await read(id);
        expect(persisted).toMatchObject({
          id,
          title: currentTitle,
          body: currentBody,
          column: "waiting_on_human",
        });
        expect(persisted.questions).toHaveLength(1);
        expect(persisted.questions[0]).toMatchObject({
          id: before.questions[0].id,
          title: currentTitle,
          body: currentBody,
          answers: [],
        });
        expect(persisted.questions[0].error).toBeUndefined();
        console.log("SEEDED", id);
        if (process.env.CARDTWICE_RESULT) {
          writeFileSync(process.env.CARDTWICE_RESULT, JSON.stringify({ id }));
        }
      }
    } finally {
      try {
        await wd?.close();
      } finally {
        if (previousWork === undefined) delete process.env.HYLLA_WORK_DB;
        else process.env.HYLLA_WORK_DB = previousWork;
        if (previousCli === undefined) delete process.env.HYLLA_E2E_HYLLA_BIN;
        else process.env.HYLLA_E2E_HYLLA_BIN = previousCli;
      }
    }
  },
  120000,
);
