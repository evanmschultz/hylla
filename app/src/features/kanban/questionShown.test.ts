import type { KanbanQuestion } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import { questionShown, raisedByTheCard } from "./questionShown";

const CARD = { title: "Pick the release name", body: "Two names are left." };
const RAISED_ID = "hylla.work@main/question/card-0190aaaa-bbbb-7ccc-8ddd-1";
const ASKED_ID = "hylla.work@main/question/0190aaaa-bbbb-7ccc-8ddd-2";

/** A question in the card's own words. */
function inCardWords(id: string, raised?: boolean): KanbanQuestion {
  return {
    id,
    author: "orchestrator",
    title: CARD.title,
    body: CARD.body,
    caused_by: null,
    answers: [],
    ...(raised === undefined ? {} : { raised_by_card: raised }),
  };
}

describe("which question is the card's own", () => {
  it("is what the backend says, whatever the id looks like", () => {
    expect(raisedByTheCard(inCardWords(ASKED_ID, true))).toBe(true);
    expect(raisedByTheCard(inCardWords(RAISED_ID, false))).toBe(false);
  });

  it("is read from the id when the backend does not say", () => {
    expect(raisedByTheCard(inCardWords(RAISED_ID))).toBe(true);
    expect(raisedByTheCard(inCardWords(ASKED_ID))).toBe(false);
  });

  it("on a card that raised none, the first question in its words stands for it", () => {
    const first = inCardWords(ASKED_ID, false);
    const second = inCardWords(`${ASKED_ID}-b`, false);
    const card = { ...CARD, questions: [first, second] };
    expect(questionShown(first, card)).toEqual({
      headline: null,
      detail: null,
    });
    const later = questionShown(second, card);
    expect(later.headline).not.toBeNull();
    expect(later.detail).not.toBeNull();
  });

  it("beside the card's own question, one asked in its words keeps them", () => {
    const own = inCardWords(RAISED_ID, true);
    const asked = inCardWords(ASKED_ID, false);
    const card = { ...CARD, questions: [asked, own] };
    expect(questionShown(own, card).headline).toBeNull();
    const shown = questionShown(asked, card);
    expect(shown.headline).not.toBeNull();
    expect(shown.detail).not.toBeNull();
  });

  it("draws only the card's own question without its words", () => {
    expect(questionShown(inCardWords(ASKED_ID, true), CARD)).toEqual({
      headline: null,
      detail: null,
    });
    const asked = questionShown(inCardWords(RAISED_ID, false), CARD);
    expect(asked.headline).not.toBeNull();
    expect(asked.detail).not.toBeNull();
  });
});
