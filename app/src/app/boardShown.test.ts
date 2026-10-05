import { describe, expect, it } from "vitest";
import { boardOnScreen } from "./boardShown";

const VIEW = "view:kanban";
const desk = {
  compact: false,
  activeTabKind: "terminal",
  main: { order: ["tabs"], minimized: [] },
  view: VIEW,
  inSidebar: false,
};

describe("whether the board is on screen for a linked question", () => {
  // The desktop's board is a view, never the tab in front, so the tab alone
  // cannot say it is shown; read wrongly, every notice moves the board.
  it("on the desktop, counts the board open in the main area", () => {
    expect(
      boardOnScreen({
        ...desk,
        main: { order: ["tabs", VIEW], minimized: [] },
      }),
    ).toBe(true);
  });

  it("on the desktop, counts the board live in its sidebar", () => {
    expect(boardOnScreen({ ...desk, inSidebar: true })).toBe(true);
  });

  it("on the desktop, does not count a minimized board, or one not open", () => {
    expect(
      boardOnScreen({
        ...desk,
        main: { order: ["tabs", VIEW], minimized: [VIEW] },
      }),
    ).toBe(false);
    expect(boardOnScreen(desk)).toBe(false);
  });

  it("on the phone, counts only the board tab in front", () => {
    const phone = { ...desk, compact: true };
    expect(boardOnScreen({ ...phone, activeTabKind: "kanban" })).toBe(true);
    // A desktop layout left in the row says nothing about the phone's screen.
    expect(
      boardOnScreen({
        ...phone,
        main: { order: ["tabs", VIEW], minimized: [] },
        inSidebar: true,
      }),
    ).toBe(false);
  });
});
