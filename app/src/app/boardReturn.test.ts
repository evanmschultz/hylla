import { describe, expect, it } from "vitest";
import { type BoardPlace, returnSteps } from "./boardReturn";

const BOARD = "board";
const at = (p: Partial<BoardPlace>): BoardPlace => ({
  inMain: false,
  minimized: false,
  sidebarShows: null,
  ...p,
});

describe("the way back from a card a push opened, on the desktop", () => {
  it.each([
    [
      "closes the main-area board the push opened",
      at({}),
      at({ inMain: true }),
      [{ kind: "close-main" }],
    ],
    [
      "minimizes again the board the push restored",
      at({ inMain: true, minimized: true }),
      at({ inMain: true }),
      [{ kind: "minimize" }],
    ],
    [
      "shows the sidebar's own view again",
      at({ sidebarShows: "graph" }),
      at({ sidebarShows: BOARD }),
      [{ kind: "sidebar", show: "graph" }],
    ],
    [
      "folds again the sidebar the push unfolded",
      at({ sidebarShows: null }),
      at({ sidebarShows: BOARD }),
      [{ kind: "sidebar", show: null }],
    ],
    [
      "changes nothing when the board was already on screen",
      at({ inMain: true }),
      at({ inMain: true }),
      [],
    ],
    [
      "leaves a board the person moved since where they put it",
      at({}),
      at({ sidebarShows: BOARD, inMain: false }),
      [{ kind: "sidebar", show: null }],
    ],
    [
      "takes out the board the push opened, minimized since",
      at({}),
      at({ inMain: true, minimized: true }),
      [{ kind: "close-main" }],
    ],
  ] as const)("%s", (_name, before, now, steps) => {
    expect(returnSteps(before, now, BOARD)).toEqual(steps);
  });
});
