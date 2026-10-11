/**
 * The bell's question notices leave it once they are dealt with: opened, from
 * the bell or anywhere else, or answered, by anyone.
 */

import type { KanbanBoard } from "@/lib/hylla/types";
import { useAgentStore } from "@/modules/agents/store/agentStore";

/** The person opened the card these questions are on. */
export function dropOpenedQuestions(questionIds: readonly string[]): void {
  useAgentStore.getState().dropQuestionNotifications(questionIds);
}

/**
 * Drops every notice whose question this board shows answered. A question
 * the board does not show is kept: a read taken just before it was asked
 * cannot say it was answered.
 */
export function dropAnsweredQuestions(board: KanbanBoard): void {
  const answered = [...board.cards, ...board.free_cards].flatMap((card) =>
    card.questions.filter((q) => q.answers.length > 0).map((q) => q.id),
  );
  useAgentStore.getState().dropQuestionNotifications(answered);
}
