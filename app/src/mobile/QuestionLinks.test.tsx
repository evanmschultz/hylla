// @vitest-environment jsdom

import {
  pendingQuestion,
  requestQuestion,
  settleQuestion,
  useOpenBoardOnLinkedQuestion,
} from "@/lib/questionLink";
import { pendingTerminal, settleTerminal } from "@/lib/terminalLink";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  OPENING,
  OPENING_TERMINAL,
  QUESTION_LINK_EVENT,
  QuestionLinks,
  UNKNOWN_LINK,
} from "./QuestionLinks";

/**
 * The phone shell at the IPC boundary: the links iOS opened the app with,
 * held until taken (`question_link_take` in
 * `mobile/src-tauri/src/question_link.rs`), and the event it fires when one
 * arrives while the app runs.
 */
const native = { queue: [] as unknown[], takes: 0 };

const Q = "hylla-work@main/question/q1";

beforeEach(() => {
  native.queue = [];
  native.takes = 0;
  mockIPC(
    (cmd) => {
      if (cmd !== "question_link_take") {
        throw new Error(`the phone shell was asked for ${cmd}`);
      }
      native.takes += 1;
      return native.queue.shift() ?? null;
    },
    { shouldMockEvents: true },
  );
});

/** A warm link arriving: the shell fires its event, as `on_opened` does. */
async function arrive(link: unknown): Promise<void> {
  native.queue.push(link);
  await act(async () => {
    await emit(QUESTION_LINK_EVENT);
  });
}

afterEach(async () => {
  cleanup();
  // An unmount releases its listener once `listen` has resolved; that must
  // reach the mocked runtime before it is removed.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  const left = pendingQuestion();
  if (left !== null) settleQuestion(left);
  const terminal = pendingTerminal();
  if (terminal !== null) settleTerminal(terminal);
});

/** Counts board opens the way App wires them. */
function BoardOpener({
  onOpen,
  shown = false,
}: {
  onOpen: () => void;
  shown?: boolean;
}) {
  useOpenBoardOnLinkedQuestion(onOpen, shown, undefined, true);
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
});

describe("QuestionLinks", () => {
  const cold = {
    kind: "pair",
    handle: "cold",
    hosts: ["10.0.0.1:4953"],
    fingerprint: "aaaa:bbbb",
  };

  it("does not replace a warm preview with a late cold reply", async () => {
    const offer = vi.fn();
    let release!: () => void;
    native.queue.push(
      new Promise((resolve) => {
        release = () => resolve(cold);
      }),
    );
    render(<QuestionLinks onPair={offer} />);
    await act(async () => {});
    const warm = { ...cold, handle: "warm" };
    await arrive(warm);
    await act(async () => release());
    expect(offer).toHaveBeenLastCalledWith(warm);
  });

  it("delivers only public previews to the pairing screen", async () => {
    const offer = vi.fn();
    native.queue.push(cold);
    const view = render(<QuestionLinks onPair={offer} />);
    await act(async () => {});
    expect(offer).toHaveBeenCalledWith(cold);
    const warm = { ...cold, handle: "warm" };
    await arrive(warm);
    expect(offer).toHaveBeenLastCalledWith(warm);
    expect(view.container.textContent).toBe("");
    await arrive({ kind: "pair", link: "raw-secret" });
    expect(screen.getByRole("alert").textContent).not.toContain("raw-secret");
    expect(offer).toHaveBeenLastCalledWith(null);
    await arrive(warm);
    await arrive({ kind: "cleared" });
    expect(offer).toHaveBeenLastCalledWith(null);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("takes the cold preview when event registration fails", async () => {
    mockIPC((cmd) => {
      if (cmd === "question_link_take") return cold;
      throw new Error("unavailable");
    });
    const offer = vi.fn();
    render(<QuestionLinks onPair={offer} />);
    await act(async () => {});
    expect(offer).toHaveBeenCalledWith(cold);
  });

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

  it("a link pressed in a card says what it is opening", async () => {
    render(<QuestionLinks />);
    await vi.waitFor(() => expect(native.takes).toBe(1));
    act(() => requestQuestion("hylla.work@main/card/c1", "card"));
    const band = await screen.findByRole("status");
    expect(band.textContent).toContain(
      "Opening the card when your computer connects.",
    );
  });

  it("a tapped comment push says it is opening the comment", async () => {
    native.queue.push({ kind: "question", id: "hylla.work@main/comment/c1" });
    render(<QuestionLinks />);
    const band = await screen.findByRole("status");
    expect(band.textContent).toContain(
      "Opening the comment when your computer connects.",
    );
  });

  it("a warm link arrives on the event and is taken then", async () => {
    render(<QuestionLinks />);
    await vi.waitFor(() => expect(native.takes).toBe(1));
    expect(pendingQuestion()).toBeNull();

    await arrive({ kind: "question", id: Q });

    await vi.waitFor(() => expect(pendingQuestion()?.id).toBe(Q));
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
    const dismiss = screen.getByRole("button", { name: "Dismiss" });
    // A phone band: 44 pt for a finger at any zoom.
    expect(dismiss.className.split(/\s+/)).toContain("h-(--touch-target)");
    fireEvent.click(dismiss);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("a payload of the wrong shape reads as unknown, never as a question", async () => {
    native.queue.push({ kind: "question", id: 7 });
    render(<QuestionLinks />);
    await screen.findByRole("alert");
    expect(pendingQuestion()).toBeNull();
  });

  it("a terminal link waits for the computer, and never reads as a question", async () => {
    native.queue.push({ kind: "terminal", id: 7, pid: 700 });
    render(<QuestionLinks />);

    const band = await screen.findByRole("status");
    expect(band.textContent).toContain(OPENING_TERMINAL);
    expect(pendingTerminal()).toMatchObject({ id: 7, pid: 700 });
    expect(pendingQuestion()).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(pendingTerminal()).toBeNull();
  });

  it("a terminal link whose id is not a number reads as unknown", async () => {
    native.queue.push({ kind: "terminal", id: "7", pid: 700 });
    render(<QuestionLinks />);
    await screen.findByRole("alert");
    expect(pendingTerminal()).toBeNull();
  });

  // Without its shell the id could name another terminal after a restart.
  it("a terminal link without its shell reads as unknown", async () => {
    for (const link of [
      { kind: "terminal", id: 7 },
      { kind: "terminal", id: 7, pid: "700" },
      { kind: "terminal", id: 7, pid: 1.5 },
      { kind: "terminal", id: 7, launch: "L1" },
    ]) {
      native.queue.push(link);
      render(<QuestionLinks />);
      await screen.findByRole("alert");
      expect(pendingTerminal()).toBeNull();
      cleanup();
    }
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
