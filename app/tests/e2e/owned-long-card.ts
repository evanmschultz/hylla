import type { Page } from "@playwright/test";
import seedBoard from "../../../fixtures/e2e-seed-board.json" with {
  type: "json",
};
import { BACKEND_URL } from "./backend";
import { clearCardDrafts } from "./board-drafts";
import { expect } from "./protocol-capture";

const PHONE = ["mobile-375x667", "webkit-375x667"] as const;
const TABLET = ["tablet-768x1024", "webkit-768x1024"] as const;
const PORTRAIT = [...PHONE, ...TABLET];
const ALL = [...PORTRAIT, "desktop-1280x800", "webkit-1280x800"];

export const LONG_CARD_PROJECTS: Readonly<Record<string, readonly string[]>> = {
  "header-phone390": PHONE,
  "header-phone375": PHONE,
  "header-routing100": PHONE,
  "header-routing150": PHONE,
  "header-recipients": ALL,
  "header-recipients390": PHONE,
  "header-draft-reload": ALL,
  "header-scroll-header": ALL,
  "header-delete-dialog": ALL,
  "typing-line": ALL,
  "typing-zoom150": PHONE,
  "typing-upright-se150": PHONE,
  "typing-upright-pro200": PHONE,
  "typing-keyboard-turn": ALL,
  "typing-landscape": PORTRAIT,
  "typing-landscape-strip": PHONE,
  "typing-landscape-tablet": TABLET,
  "bar-card-upright": PORTRAIT,
  "bar-card-sideways": PORTRAIT,
  "select-copy-card-copy": ALL,
  "card-load-error-screen": PHONE,
  "card-load-error-safari": PHONE,
};

export interface LongCardSeed {
  author: string;
  cards: {
    key: string;
    title: string;
    column: string;
    body: string;
    questions: { key: string; body: string }[];
  }[];
}

export interface LongCardAttempt {
  project: { name: string };
  repeatEachIndex: number;
}

/** Every concurrent writer owns a declared target; unsupported attempts fail before clearing. */
export function longCardDeclaration(
  info: LongCardAttempt,
  spec: string,
  fixedCase: string,
  declaration: LongCardSeed = seedBoard,
) {
  if (info.repeatEachIndex > 0)
    throw new Error("owned long cards do not support concurrent repeat-each");
  const pair = `${spec}-${fixedCase}`;
  if (!LONG_CARD_PROJECTS[pair]?.includes(info.project.name))
    throw new Error(
      `undeclared long-card allocation ${pair}/${info.project.name}`,
    );
  const key = `e2e-owned-long-${pair}-${info.project.name}`;
  const cards = declaration.cards.filter((c) => c.key === key);
  if (cards.length !== 1) throw new Error(`expected one declared card ${key}`);
  const questionKey = `${key}-q1`;
  const questions = declaration.cards
    .flatMap((c) => c.questions)
    .filter((q) => q.key === questionKey);
  const card = cards[0];
  if (
    questions.length !== 1 ||
    card.questions.length !== 1 ||
    card.questions[0].key !== questionKey
  )
    throw new Error(`expected one declared question ${questionKey}`);
  return { card, question: questions[0], author: declaration.author };
}

export async function ownedLongCard(
  page: Pick<Page, "request">,
  info: LongCardAttempt,
  spec: string,
  fixedCase: string,
  declaration: LongCardSeed = seedBoard,
) {
  const declared = longCardDeclaration(info, spec, fixedCase, declaration);
  const id = `hylla.work@main/card/${declared.card.key}`;
  const response = await page.request.get(`${BACKEND_URL}/kanban_card`, {
    params: { id },
  });
  expect(response.ok()).toBe(true);
  const { free_card: card } = await response.json();
  expect(card.id).toBe(id);
  expect(card.title).toBe(declared.card.title);
  expect(card.column).toBe(declared.card.column);
  expect(card.body).toBe("");
  expect(card.author).toBe(declared.author);
  expect(card.comments).toEqual([]);
  expect(card.questions).toHaveLength(1);
  expect(card.questions[0].id).toBe(
    `hylla.work@main/question/${declared.question.key}`,
  );
  expect(card.questions[0].author).toBe(declared.author);
  expect(card.questions[0].body).toBe(declared.question.body);
  expect(card.questions[0].title).toBeNull();
  expect(card.questions[0].caused_by).toBeNull();
  expect(card.questions[0].answers).toEqual([]);
  await clearCardDrafts(page.request, id);
  return card;
}
