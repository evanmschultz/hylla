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
}: {
  boardShown: boolean;
  openBoard: () => void;
  leaving: () => () => void;
}) {
  useOpenBoardOnLinkedQuestion(openBoard, boardShown, leaving);
  return null;
}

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
