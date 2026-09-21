// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn(async (_cmd: string, _args?: unknown) => null as unknown);
type Handler = (event: { payload: unknown }) => void;
let emit: Handler = () => {};

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invoke(cmd, args),
  transformCallback: () => 1,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (_event: string, fn: Handler) => {
    emit = fn;
    return () => {};
  },
}));

const PTY = 9;

function word(connection: number | null, device = "iPhone") {
  return {
    pty: PTY,
    holder: connection === null ? null : { device, connection },
    holdMs: 400,
  };
}

function takes(): unknown[][] {
  return invoke.mock.calls.filter((c) => c[0] === "terminal_take");
}

async function shown(): Promise<typeof import("./TerminalOwnerCursor")> {
  const mod = await import("./TerminalOwnerCursor");
  render(<mod.TerminalOwnerCursor pty={PTY} />);
  await vi.waitFor(() => expect(typeof emit).toBe("function"));
  return mod;
}

beforeEach(() => {
  vi.resetModules();
  invoke.mockReset();
  invoke.mockImplementation(async () => null);
});

afterEach(cleanup);

describe("the terminal ownership cursor", () => {
  it("shows nothing at all while nobody holds the terminal", async () => {
    await shown();

    expect([
      screen.queryByTestId("terminal-owner-blur"),
      screen.queryByTestId("terminal-owner-dot"),
    ]).toEqual([null, null]);
  });

  it("dims and says how to take it back when the other device holds it", async () => {
    await shown();
    emit({ payload: word(3) });

    const blur = await screen.findByTestId("terminal-owner-blur");
    expect([
      blur.textContent,
      blur.getAttribute("aria-label"),
      blur.className.includes("backdrop-blur-[2px]"),
    ]).toEqual([
      "Click or typeiPhone is typing",
      "iPhone is typing. Click or type to take this terminal.",
      true,
    ]);
  });

  /**
   * The side that HOLDS it says so quietly — the system microphone dot, not a
   * banner — and nothing it draws can swallow a pointer.
   */
  it("marks its own hold with a dot that takes no pointer", async () => {
    const { rememberMyConnection } = await import("./lib/terminalOwner");
    rememberMyConnection(0);
    await shown();
    emit({ payload: word(0, "this Mac") });

    const dot = await screen.findByTestId("terminal-owner-dot");
    expect([
      dot.textContent,
      dot.className.includes("pointer-events-none"),
      screen.queryByTestId("terminal-owner-blur"),
    ]).toEqual(["Yours", true, null]);
  });

  /**
   * DESKTOP HOTKEYS MUST NOT STEAL OWNERSHIP. Ownership moves on bytes going
   * into the session, or on a pointer saying the same thing. The cursor binds
   * NO key listener at all, so a shortcut the app handles — which never reaches
   * the PTY — cannot move it. The pointer assertion is the positive control:
   * the same instrument that sees nothing for the keys sees the tap.
   */
  it("is not taken by a hotkey, and is taken by a pointer", async () => {
    await shown();
    emit({ payload: word(3) });
    const blur = await screen.findByTestId("terminal-owner-blur");

    for (const key of ["k", "t", "c", "p"]) {
      fireEvent.keyDown(document, { key, metaKey: true });
      fireEvent.keyDown(blur, { key, metaKey: true });
      fireEvent.keyDown(window, { key, ctrlKey: true, shiftKey: true });
    }
    const afterKeys = takes().length;
    fireEvent.pointerDown(blur);

    expect([afterKeys, takes()]).toEqual([0, [["terminal_take", { id: PTY }]]]);
  });

  /**
   * Who holds a terminal nobody else can reach is not a question. A user who
   * has never paired a phone must never see a mark on their own terminal.
   */
  it("asks for a device on the link before a desktop terminal is marked", async () => {
    const { sharedWithAnotherDevice } = await import("./TerminalOwnerCursor");

    expect([
      sharedWithAnotherDevice([]),
      sharedWithAnotherDevice([
        { connection: 7, deviceId: "d", label: "iPhone" },
      ]),
    ]).toEqual([false, true]);
  });

  it("draws nothing before a session is bound", async () => {
    const mod = await import("./TerminalOwnerCursor");
    render(<mod.TerminalOwnerCursor pty={null} />);

    expect([
      screen.queryByTestId("terminal-owner-blur"),
      invoke.mock.calls.filter((c) => c[0] === "terminal_owner"),
    ]).toEqual([null, []]);
  });
});
