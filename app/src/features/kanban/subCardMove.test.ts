import type { KanbanFreeCard } from "@/lib/hylla";
import type { SetStateAction } from "react";
import { expect, it } from "vitest";
import { moveSubCard } from "./subCardMove";

const child = { id: "hylla.work@main/card/kid" } as KanbanFreeCard;

/** The moving and failure state as a component holds it, with each step seen. */
function held() {
  let moving: ReadonlySet<string> = new Set();
  let failures: ReadonlyMap<string, string> = new Map([[child.id, "before"]]);
  const seenMoving: boolean[] = [];
  return {
    setMoving: (next: SetStateAction<ReadonlySet<string>>) => {
      moving = typeof next === "function" ? next(moving) : next;
      seenMoving.push(moving.has(child.id));
    },
    setFailures: (next: SetStateAction<ReadonlyMap<string, string>>) => {
      failures = typeof next === "function" ? next(failures) : next;
    },
    now: () => ({ moving: seenMoving, failure: failures.get(child.id) }),
  };
}

// Each case: what the move does, and why the card is left unmoved, if it is.
const cases: [string, () => Promise<boolean>, string | undefined][] = [
  ["moved", async () => true, undefined],
  [
    "left where it was",
    async () => false,
    "Card not moved. Its state has not changed.",
  ],
  [
    "refused",
    async () => {
      throw new Error("the card changed since");
    },
    "the card changed since",
  ],
  [
    "refused with no error",
    async () => {
      throw "no desktop";
    },
    "no desktop",
  ],
];

it("marks the card moving only while the move is on its way, and keeps why it failed", async () => {
  for (const [what, onMove, failure] of cases) {
    const state = held();
    let movingDuring: boolean | undefined;
    await moveSubCard(
      () => {
        const seen = state.now().moving;
        movingDuring = seen[seen.length - 1];
        return onMove();
      },
      state.setMoving,
      state.setFailures,
      child,
      "done",
    );
    expect(movingDuring, what).toBe(true);
    expect(state.now(), what).toEqual({ moving: [true, false], failure });
  }
});

it("does nothing when nothing can move the card", async () => {
  const state = held();
  await moveSubCard(
    undefined,
    state.setMoving,
    state.setFailures,
    child,
    "done",
  );
  expect(state.now()).toEqual({ moving: [], failure: "before" });
});
