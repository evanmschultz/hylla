// @vitest-environment jsdom

import {
  pendingQuestion,
  requestQuestion,
  returnFromLink,
  settleQuestion,
  useOpenBoardOnLinkedQuestion,
} from "@/lib/questionLink";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const native = vi.hoisted(() => ({
  queue: [] as unknown[],
  takes: 0,
  listener: null as null | (() => void),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    if (cmd !== "question_link_take") throw new Error(`unexpected ${cmd}`);
    native.takes += 1;
    return native.queue.shift() ?? null;
  }),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (event: string, handler: () => void) => {
    if (event !== "hylla://question-link")
      throw new Error(`unexpected ${event}`);
    native.listener = handler;
    return () => {
      native.listener = null;
    };
  }),
}));

import { OPENING, QuestionLinks, UNKNOWN_LINK } from "./QuestionLinks";

const Q = "hylla-work@main/question/q1";

beforeEach(() => {
  native.queue = [];
  native.takes = 0;
  native.listener = null;
});

afterEach(() => {
  cleanup();
  const left = pendingQuestion();
  if (left !== null) settleQuestion(left);
});

/** Counts board opens the way App wires them. */
function BoardOpener({
  onOpen,
  shown = false,
}: {
  onOpen: () => (() => void) | undefined;
  shown?: boolean;
}) {
  useOpenBoardOnLinkedQuestion(onOpen, shown);
  return null;
}

describe("useOpenBoardOnLinkedQuestion", () => {
  // Measured on the simulator: the phone attaches the desktop's session tab on
  // connect, after the board opened, and the question never reached the board.
  it("brings the board back while a question waits and another tab took the front", () => {
    const onOpen = vi.fn();
    const { rerender } = render(<BoardOpener onOpen={onOpen} />);
    expect(onOpen).not.toHaveBeenCalled();

    act(() => requestQuestion(Q));
    expect(onOpen).toHaveBeenCalledTimes(1);
    rerender(<BoardOpener onOpen={onOpen} shown />);
    rerender(<BoardOpener onOpen={onOpen} shown={false} />);
    expect(onOpen).toHaveBeenCalledTimes(2);

    act(() => {
      const left = pendingQuestion();
      if (left !== null) settleQuestion(left);
    });
    rerender(<BoardOpener onOpen={onOpen} shown />);
    rerender(<BoardOpener onOpen={onOpen} shown={false} />);
    expect(onOpen).toHaveBeenCalledTimes(2);
  });

  // The session tab that steals the front is not where the person was; the
  // screen the tap first left is.
  it("remembers the screen the tap first left, and goes back there once", () => {
    const toTerminal = vi.fn();
    const toSession = vi.fn();
    const onOpen = vi
      .fn<() => (() => void) | undefined>()
      .mockReturnValueOnce(toTerminal)
      .mockReturnValueOnce(toSession);
    const { rerender } = render(<BoardOpener onOpen={onOpen} />);
    act(() => requestQuestion(Q));
    const seq = pendingQuestion()?.seq ?? -1;
    rerender(<BoardOpener onOpen={onOpen} shown />);
    rerender(<BoardOpener onOpen={onOpen} shown={false} />);
    expect(onOpen).toHaveBeenCalledTimes(2);

    expect(returnFromLink(seq + 1)).toBe(false);
    expect(returnFromLink(seq)).toBe(true);
    expect(toTerminal).toHaveBeenCalledTimes(1);
    expect(toSession).not.toHaveBeenCalled();
    expect(returnFromLink(seq)).toBe(false);
    expect(toTerminal).toHaveBeenCalledTimes(1);
  });
});

describe("QuestionLinks", () => {
  it("a cold start's link is taken on mount and opens the board once", async () => {
    native.queue.push({ kind: "question", id: Q });
    const onOpen = vi.fn();
    render(
      <>
        <QuestionLinks />
        <BoardOpener onOpen={onOpen} />
      </>,
    );

    const band = await screen.findByRole("status");
    expect(band.textContent).toContain(OPENING);
    expect(pendingQuestion()?.id).toBe(Q);
    expect(onOpen).toHaveBeenCalledTimes(1);
  });

  it("a warm link arrives on the event and is taken then", async () => {
    render(<QuestionLinks />);
    await act(async () => {});
    expect(native.listener).not.toBeNull();
    expect(pendingQuestion()).toBeNull();

    native.queue.push({ kind: "question", id: Q });
    await act(async () => native.listener?.());

    expect(pendingQuestion()?.id).toBe(Q);
    expect(native.takes).toBe(2);
  });

  it("a link this build cannot open says so in one line, and asks for nothing", async () => {
    native.queue.push({ kind: "unknown" });
    const onOpen = vi.fn();
    render(
      <>
        <QuestionLinks />
        <BoardOpener onOpen={onOpen} />
      </>,
    );

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(UNKNOWN_LINK);
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(pendingQuestion()).toBeNull();
    expect(onOpen).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("a payload of the wrong shape reads as unknown, never as a question", async () => {
    native.queue.push({ kind: "question", id: 7 });
    render(<QuestionLinks />);
    await screen.findByRole("alert");
    expect(pendingQuestion()).toBeNull();
  });

  it("dismissing the waiting line drops the question", async () => {
    native.queue.push({ kind: "question", id: Q });
    render(<QuestionLinks />);
    await screen.findByRole("status");
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(pendingQuestion()).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
  });
});
