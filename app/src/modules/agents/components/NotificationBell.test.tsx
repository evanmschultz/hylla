// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The Tauri bridge is the boundary: in place before any module loads, since
// the real notice opener pulls in terminal code that listens for events as it
// loads. The bell asks only whether an agent's hooks are on.
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC(
    (cmd) => {
      if (cmd !== "agent_hooks_status")
        throw new Error(`the bell was asked for ${cmd}`);
      return false;
    },
    { shouldMockEvents: true },
  );
});

import { pendingQuestion, settleQuestion } from "@/lib/questionLink";
import { useAgentStore } from "../store/agentStore";
import { NotificationBell } from "./NotificationBell";

beforeAll(() => {
  // jsdom ships no ResizeObserver; the popover measures its anchor.
  (globalThis as Record<string, unknown>).ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(() => {
  cleanup();
  const left = pendingQuestion();
  if (left) settleQuestion(left);
  useAgentStore.setState({ notifications: [] });
});

const Q = "hylla.work@main/question/q1";

function openBell(onActivate = vi.fn()) {
  render(
    <NotificationBell onActivate={onActivate} onActivateLocal={vi.fn()} />,
  );
  fireEvent.click(screen.getByTitle("Agent notifications"));
  return onActivate;
}

describe("a bell row", () => {
  it("for a board question opens that question, never a terminal", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "orchestrator",
      kind: "question",
      tabId: 0,
      leafId: 0,
      title: "Which lane?",
      questionId: Q,
    });
    const onActivate = openBell();

    fireEvent.click(await screen.findByText("Which lane?"));

    // Straight to the board, which reads itself for it: the question waits
    // for the board to open it, and no terminal moved.
    expect(pendingQuestion()?.id).toBe(Q);
    expect(onActivate).not.toHaveBeenCalled();
  });

  it("for a terminal goes to that terminal", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 4,
      leafId: 5,
      title: "cargo",
    });
    const onActivate = openBell();

    fireEvent.click(await screen.findByText("cargo"));

    expect(onActivate).toHaveBeenCalledWith(4, 5);
    expect(pendingQuestion()).toBeNull();
  });

  it("says first that it is a question or a comment, and only the title is cut short", async () => {
    const long =
      "A card title long enough that the row cannot show all of it at once";
    for (const kind of ["question", "comment"] as const)
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "orchestrator",
        kind,
        tabId: 0,
        leafId: 0,
        title: long,
        questionId: `hylla.work@main/${kind}/x`,
      });
    openBell();

    for (const kind of ["Question", "Comment"]) {
      const row = await screen.findByRole("button", {
        name: new RegExp(`^${kind} · ${long}`),
      });
      const said = within(row).getByText(kind);
      // The kind sits outside the part that is cut short, which holds the
      // title alone.
      expect(said.closest(".truncate")).toBeNull();
      expect(within(row).getByText(long).classList).toContain("truncate");
    }
  });

  it("leaves the list once it is opened, and the others stay", async () => {
    const push = (title: string, questionId?: string) =>
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "orchestrator",
        kind: questionId === undefined ? "command" : "question",
        tabId: 4,
        leafId: 5,
        title,
        questionId,
      });
    push("cargo");
    push("Which lane?", Q);
    push("Ship it?", "hylla.work@main/question/q2");
    openBell();

    fireEvent.click(await screen.findByText("Which lane?"));
    expect(useAgentStore.getState().notifications.map((n) => n.title)).toEqual([
      "Ship it?",
      "cargo",
    ]);

    fireEvent.click(screen.getByTitle("Agent notifications"));
    expect(screen.queryByText("Which lane?")).toBeNull();
    fireEvent.click(await screen.findByText("cargo"));
    expect(useAgentStore.getState().notifications.map((n) => n.title)).toEqual([
      "Ship it?",
    ]);
  });
});

describe("the bell's question notices", () => {
  it("leave once their question is opened or answered, whoever does it", async () => {
    const { dropAnsweredQuestions, dropOpenedQuestions } =
      await vi.importActual<typeof import("@/modules/notices/bell")>(
        "@/modules/notices/bell",
      );
    const push = (questionId: string) =>
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "orchestrator",
        kind: "question",
        tabId: 0,
        leafId: 0,
        title: questionId,
        questionId,
      });
    push("q-open");
    push("q-answered");
    push("q-unread");
    push("q-not-on-board");
    const ids = () =>
      useAgentStore.getState().notifications.map((n) => n.questionId);

    dropOpenedQuestions(["q-open"]);
    expect(ids()).toEqual(["q-not-on-board", "q-unread", "q-answered"]);

    const question = (id: string, answered: boolean) => ({
      id,
      author: "orchestrator",
      title: null,
      body: "?",
      caused_by: null,
      answers: answered ? [{ id: "a", author: "developer", body: "yes" }] : [],
    });
    dropAnsweredQuestions({
      columns: [],
      runs: [],
      cards: [],
      free_cards: [
        {
          id: "card",
          title: "Card",
          column: "waiting_on_human",
          branch: null,
          body: "",
          version: "v1",
          author: "orchestrator",
          created_seq: 1,
          topped_seq: 1,
          updated_seq: 1,
          comments: [],
          questions: [
            question("q-answered", true),
            question("q-unread", false),
          ],
          outcomes: [],
        },
      ],
    });
    // A question the read does not show is kept: it may predate the ask.
    expect(ids()).toEqual(["q-not-on-board", "q-unread"]);
  });
});
