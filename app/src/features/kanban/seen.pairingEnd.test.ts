// @vitest-environment jsdom

/**
 * Which cards and comments a person saw belong to the computer they were
 * paired with: a pairing's end takes them from this device and from memory,
 * and the next pairing reads its board as on a first start.
 */

import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { onPairingEndLeft } from "@/lib/pairingEndLeft";
import { endPairing } from "@/lib/remote/linkStatus";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { countCommentsOnce, markSeen, seenQuestions } from "./seen";

beforeEach(() => {
  stubDraftStorage();
});
afterEach(() => {
  endPairing();
  vi.unstubAllGlobals();
});

const card = (
  key: string,
  extra: Partial<KanbanFreeCard> = {},
): KanbanFreeCard => ({
  id: `hylla.work@main/card/${key}`,
  title: `Card ${key}`,
  column: "backlog",
  branch: null,
  body: "",
  version: `${key}-v`,
  author: "orchestrator",
  created_seq: 1,
  topped_seq: 1,
  updated_seq: 1,
  comments: [],
  questions: [],
  outcomes: [],
  ...extra,
});
const boardWith = (...cards: KanbanFreeCard[]): KanbanBoard => ({
  columns: [{ name: "backlog", position: 0 }],
  runs: [],
  cards: [],
  free_cards: cards,
});
const commented = (id: string) =>
  card(id, { comments: [{ id, author: "orchestrator", body: "" }] });

function boardKeys(): string[] {
  const keys: string[] = [];
  for (let i = 0; i < localStorage.length; i++) {
    const key = localStorage.key(i);
    if (key?.startsWith("hylla:board")) keys.push(key);
  }
  return keys;
}

describe("a pairing's end forgets what was seen on that computer's board", () => {
  it("removes the seen ids from this device and from memory", () => {
    countCommentsOnce(boardWith(commented("old-comment")));
    markSeen(["old-question"]);
    expect(boardKeys().length).toBeGreaterThan(0);

    endPairing();

    expect(boardKeys()).toEqual([]);
    expect([...seenQuestions()]).toEqual([]);
  });

  it("forgets what was held in memory while this device refused to keep it", () => {
    const refusing = {
      getItem: () => null,
      setItem: () => {
        throw new Error("full");
      },
      removeItem: () => {},
      clear: () => {},
      key: () => null,
      length: 0,
    } satisfies Storage;
    vi.stubGlobal("localStorage", refusing);
    countCommentsOnce(boardWith(commented("held-comment")));
    markSeen(["held-question"]);
    expect(seenQuestions().has("held-question")).toBe(true);

    endPairing();

    expect([...seenQuestions()]).toEqual([]);
    // Counted only in memory before; the next board is counted afresh.
    countCommentsOnce(boardWith(commented("next-comment")));
    expect([...seenQuestions()]).toEqual(["next-comment"]);
  });

  it("says what stays to the screen a sign-out lands on, and that nothing does once it goes", () => {
    const heard: [string, string | null][] = [];
    const stop = onPairingEndLeft((kind, why) => {
      if (kind === "seen") heard.push([kind, why]);
    });
    const refusing = {
      getItem: () => null,
      setItem: () => {},
      removeItem: () => {
        throw new Error("the disk is locked");
      },
      clear: () => {},
      key: () => null,
      length: 0,
    } satisfies Storage;
    vi.stubGlobal("localStorage", refusing);
    endPairing();
    vi.unstubAllGlobals();
    stubDraftStorage();
    endPairing();
    stop();

    expect(heard).toEqual([
      ["seen", "They stay on this device. the disk is locked"],
      ["seen", null],
    ]);
  });

  it("reads the next pairing's board as on a first start", () => {
    countCommentsOnce(boardWith(commented("old-comment")));
    endPairing();

    countCommentsOnce(boardWith(commented("new-comment")));

    expect([...seenQuestions()]).toEqual(["new-comment"]);
  });
});
