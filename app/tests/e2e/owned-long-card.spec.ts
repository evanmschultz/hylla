import type { Page } from "@playwright/test";
import seedBoard from "../../../fixtures/e2e-seed-board.json" with {
  type: "json",
};
import {
  type LongCardAttempt,
  type LongCardSeed,
  longCardDeclaration,
  ownedLongCard,
} from "./owned-long-card";
import { expect, test } from "./protocol-capture";

const PHONE_INFO: LongCardAttempt = {
  project: { name: "mobile-375x667" },
  repeatEachIndex: 0,
};

test("owned long-card declarations reject unsupported attempts before page access", async () => {
  let requests = 0;
  const page: Pick<Page, "request"> = {
    get request(): never {
      requests++;
      throw new Error("request accessed before declaration validation");
    },
  };
  await expect(
    ownedLongCard(
      page,
      { ...PHONE_INFO, repeatEachIndex: 1 },
      "header",
      "phone375",
    ),
  ).rejects.toThrow("repeat-each");
  await expect(
    ownedLongCard(page, PHONE_INFO, "header", "not-declared"),
  ).rejects.toThrow("undeclared long-card allocation");
  await expect(
    ownedLongCard(page, PHONE_INFO, "header", "phone375", {
      ...seedBoard,
      cards: [],
    }),
  ).rejects.toThrow("expected one declared card");
  await expect(
    ownedLongCard(
      page,
      {
        ...PHONE_INFO,
        project: { ...PHONE_INFO.project, name: "desktop-1280x800" },
      },
      "header",
      "phone375",
    ),
  ).rejects.toThrow("undeclared long-card allocation");
  const declared = longCardDeclaration(PHONE_INFO, "header", "phone375");
  const missingQuestion: LongCardSeed = {
    ...seedBoard,
    cards: seedBoard.cards.map((c) =>
      c.key === declared.card.key ? { ...c, questions: [] } : c,
    ),
  };
  await expect(
    ownedLongCard(page, PHONE_INFO, "header", "phone375", missingQuestion),
  ).rejects.toThrow("expected one declared question");
  expect(requests).toBe(0);
});

test("owned long-card declarations require unique card and question keys", () => {
  const declared = longCardDeclaration(PHONE_INFO, "header", "phone375");
  const withoutCard = {
    ...seedBoard,
    cards: seedBoard.cards.filter((c) => c.key !== declared.card.key),
  };
  expect(() =>
    longCardDeclaration(PHONE_INFO, "header", "phone375", withoutCard),
  ).toThrow("expected one declared card");
  const withoutQuestion: LongCardSeed = {
    ...seedBoard,
    cards: seedBoard.cards.map((c) =>
      c.key === declared.card.key ? { ...c, questions: [] } : c,
    ),
  };
  expect(() =>
    longCardDeclaration(PHONE_INFO, "header", "phone375", withoutQuestion),
  ).toThrow("expected one declared question");
  const duplicateCard = {
    ...seedBoard,
    cards: [...seedBoard.cards, declared.card],
  };
  expect(() =>
    longCardDeclaration(PHONE_INFO, "header", "phone375", duplicateCard),
  ).toThrow("expected one declared card");
  const duplicateQuestion: LongCardSeed = {
    ...seedBoard,
    cards: seedBoard.cards.map((c) =>
      c.key === declared.card.key
        ? { ...c, questions: [...c.questions, declared.question] }
        : c,
    ),
  };
  expect(() =>
    longCardDeclaration(PHONE_INFO, "header", "phone375", duplicateQuestion),
  ).toThrow("expected one declared question");
});

test("owned long-card declarations accept a declared pair without changing its identity", () => {
  const declared = longCardDeclaration(PHONE_INFO, "header", "phone375");
  expect(declared.card.key).toBe(
    "e2e-owned-long-header-phone375-mobile-375x667",
  );
  expect(declared.question.key).toBe(`${declared.card.key}-q1`);
  expect(declared.card.body).toBe("");
  expect(declared.author).toBe(seedBoard.author);
});
