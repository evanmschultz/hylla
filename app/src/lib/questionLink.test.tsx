// @vitest-environment jsdom

import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  forgetLinkedReturn,
  leaveLinkedQuestion,
  pendingQuestion,
  requestQuestion,
  settleQuestion,
  useOpenBoardOnLinkedQuestion,
} from "./questionLink";

afterEach(() => {
  cleanup();
  const left = pendingQuestion();
  if (left !== null) settleQuestion(left);
  leaveLinkedQuestion();
});

function Shell({
  boardShown,
  openBoard,
  leaving,
  restored = true,
}: {
  boardShown: boolean;
  openBoard: () => void;
  leaving: () => () => void;
  restored?: boolean;
}) {
  useOpenBoardOnLinkedQuestion(openBoard, boardShown, leaving, restored);
  return null;
}

describe("what a tap names", () => {
  // A push carries only an id; the words said while it opens, or when it is
  // gone, name what the id is, as the board names it.
  it.each([
    ["hylla.work@main/comment/c1", "comment"],
    ["hylla.work@main/question/q1", "question"],
    ["hylla.work@main/answer/a1", "reply"],
    ["hylla.work@main/outcome/o1", "outcome"],
    ["hylla.work@main/card/k1", "card"],
  ])("%s names its %s", (id, what) => {
    requestQuestion(id);
    expect(pendingQuestion()?.what).toBe(what);
  });

  it("an id that names no item reads as a question, the one thing a push names", () => {
    for (const id of ["q1", "hylla.work@main/run/r1", "x@main/comment/c1"]) {
      requestQuestion(id);
      expect(pendingQuestion()?.what).toBe("question");
    }
  });
});

describe("a question tapped before the workbench is restored", () => {
  /**
   * A cold start from a tapped push: the link is taken before the saved tabs
   * come back, and putting them back sets the saved front tab. A board opened
   * before that is replaced under the reader, so it waits.
   */
  it("brings the board forward only once the saved tabs are back", () => {
    const back = vi.fn();
    const leaving = vi.fn(() => back);
    const openBoard = vi.fn();
    const view = render(
      <Shell
        boardShown={false}
        openBoard={openBoard}
        leaving={leaving}
        restored={false}
      />,
    );
    act(() => requestQuestion("q1"));
    const early = {
      opened: openBoard.mock.calls.length,
      asked: leaving.mock.calls.length,
    };

    view.rerender(
      <Shell boardShown={false} openBoard={openBoard} leaving={leaving} />,
    );

    expect({
      early,
      opened: openBoard.mock.calls.length,
      asked: leaving.mock.calls.length,
      pending: pendingQuestion()?.id,
    }).toEqual({
      early: { opened: 0, asked: 0 },
      opened: 1,
      asked: 1,
      pending: "q1",
    });
  });
});

describe("leaving a question a tap opened", () => {
  it("goes back to the screen the tap took the reader from, once", () => {
    const back = vi.fn();
    const leaving = vi.fn(() => back);
    const openBoard = vi.fn();
    render(
      <Shell boardShown={false} openBoard={openBoard} leaving={leaving} />,
    );

    act(() => requestQuestion("q1"));
    expect(openBoard).toHaveBeenCalledTimes(1);
    expect(leaving).toHaveBeenCalledTimes(1);

    leaveLinkedQuestion();
    leaveLinkedQuestion();
    expect(back).toHaveBeenCalledTimes(1);
  });

  it("stays on the board when the reader came from it", () => {
    const back = vi.fn();
    const leaving = vi.fn(() => back);
    render(<Shell boardShown openBoard={vi.fn()} leaving={leaving} />);

    act(() => requestQuestion("q1"));
    leaveLinkedQuestion();

    expect(leaving).not.toHaveBeenCalled();
    expect(back).not.toHaveBeenCalled();
  });

  /**
   * The phone attaches the desktop's terminal on connect, which can push in
   * front of the board before it reads. That tab was never the reader's.
   */
  it("keeps the first screen when another tab pushes in front of the board", () => {
    const first = vi.fn();
    const second = vi.fn();
    const leaving = vi.fn().mockReturnValueOnce(first).mockReturnValue(second);
    const openBoard = vi.fn();
    const view = render(
      <Shell boardShown={false} openBoard={openBoard} leaving={leaving} />,
    );
    act(() => requestQuestion("q1"));
    view.rerender(<Shell boardShown openBoard={openBoard} leaving={leaving} />);
    view.rerender(
      <Shell boardShown={false} openBoard={openBoard} leaving={leaving} />,
    );
    expect(openBoard).toHaveBeenCalledTimes(2);

    leaveLinkedQuestion();
    expect(first).toHaveBeenCalledTimes(1);
    expect(second).not.toHaveBeenCalled();
  });

  it("keeps the first screen when a second tap lands on the board the first one opened", () => {
    const back = vi.fn();
    const leaving = vi.fn(() => back);
    const openBoard = vi.fn();
    const view = render(
      <Shell boardShown={false} openBoard={openBoard} leaving={leaving} />,
    );
    act(() => requestQuestion("q1"));
    view.rerender(<Shell boardShown openBoard={openBoard} leaving={leaving} />);
    act(() => requestQuestion("q2"));
    leaveLinkedQuestion();
    expect(back).toHaveBeenCalledTimes(1);
  });

  it("goes nowhere once the reader went elsewhere on their own", () => {
    const back = vi.fn();
    render(
      <Shell boardShown={false} openBoard={vi.fn()} leaving={() => back} />,
    );
    act(() => requestQuestion("q1"));
    forgetLinkedReturn();
    leaveLinkedQuestion();
    expect(back).not.toHaveBeenCalled();
  });
});
