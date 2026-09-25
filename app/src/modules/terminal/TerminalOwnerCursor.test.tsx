// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";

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
  const holder = connection === null ? null : { device, connection };
  return { pty: PTY, holder, holdMs: 400, owner: holder };
}

function takes(): unknown[][] {
  return invoke.mock.calls.filter((c) => c[0] === "terminal_take");
}

async function shown(
  onTap?: () => void,
): Promise<typeof import("./TerminalOwnerCursor")> {
  const mod = await import("./TerminalOwnerCursor");
  render(
    <div>
      <textarea data-testid="terminal-input" />
      <mod.TerminalOwnerCursor pty={PTY} onTap={onTap} />
    </div>,
  );
  await vi.waitFor(() => expect(typeof emit).toBe("function"));
  return mod;
}

// The first import transforms the whole module graph; paid once here rather
// than inside whichever test happens to run first.
beforeAll(async () => {
  await import("./TerminalOwnerCursor");
}, 60_000);

beforeEach(() => {
  vi.resetModules();
  invoke.mockReset();
  invoke.mockImplementation(async () => null);
});

afterEach(cleanup);

describe("the terminal ownership cursor", () => {
  it("shows nothing at all while nobody has taken the terminal", async () => {
    await shown();

    expect([
      screen.queryByTestId("terminal-owner-blur"),
      screen.queryByTestId("terminal-owner-dot"),
    ]).toEqual([null, null]);
  });

  it("blurs and says who has control and how to take it", async () => {
    await shown();
    emit({ payload: word(3) });

    const blur = await screen.findByTestId("terminal-owner-blur");
    expect([
      blur.textContent,
      blur.getAttribute("role"),
      blur.className.includes("backdrop-blur-[2px]"),
    ]).toEqual([
      "iPhone has control.Click or type to take control.",
      "status",
      true,
    ]);
  });

  /**
   * The side that HOLDS it says so quietly — the system microphone dot, not a
   * banner — and nothing it draws can swallow a pointer.
   */
  it("marks its own control with a dot that takes no pointer", async () => {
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
   * THE BLUR MUST NOT TRAP THE KEYBOARD. Typing in the terminal underneath is
   * how control comes back, so focus stays there: the blur is never a tab stop
   * and a press on it never moves focus onto it.
   */
  it("leaves keyboard focus in the terminal beneath it", async () => {
    await shown();
    const input = screen.getByTestId("terminal-input");
    input.focus();
    emit({ payload: word(3) });
    const blur = await screen.findByTestId("terminal-owner-blur");

    const down = fireEvent.mouseDown(blur);

    expect([
      blur.tabIndex,
      blur.matches("button, [tabindex]"),
      down,
      document.activeElement === input,
    ]).toEqual([-1, false, false, true]);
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

  /** A take the desktop refuses is shown, and the blur stays up. */
  it("says so when the desktop refuses the take", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") {
        throw 'session_held: pty 9 is being typed on by "this Mac" (connection 0); retry_after_ms=300';
      }
      return null;
    });
    const tapped = vi.fn();
    await shown(tapped);
    emit({ payload: word(0, "this Mac") });
    emit({ payload: word(3) });
    const blur = await screen.findByTestId("terminal-owner-blur");

    fireEvent.pointerDown(blur);
    const refused = await screen.findByTestId("terminal-owner-refused");

    expect([
      refused.textContent,
      refused.getAttribute("role"),
      screen.queryByTestId("terminal-owner-blur") !== null,
      tapped.mock.calls.length,
    ]).toEqual(["Desktop is typing. Try again.", "alert", true, 1]);
  });

  /**
   * The desktop labels CONNECTIONS, not devices, so the holder it names can be
   * a phone that reconnected or a second view from this one. Telling a reader
   * their own phone holds the terminal is worse than naming nobody.
   */
  it("never names the reader's own device, on the blur or the refusal", async () => {
    const { thisDevice } = await import("@/modules/sidebar/lib/desktopSession");
    const own = thisDevice();
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") {
        throw `session_held: pty ${PTY} is being typed on by ${JSON.stringify(own)} (connection 4); retry_after_ms=300`;
      }
      return null;
    });
    await shown();
    emit({ payload: word(4, own) });
    const blur = await screen.findByTestId("terminal-owner-blur");

    fireEvent.pointerDown(blur);
    const refused = await screen.findByTestId("terminal-owner-refused");

    expect([blur.textContent, blur.textContent?.includes(own)]).toEqual([
      "Someone else has control.Click or type to take control.Someone else is typing. Try again.",
      false,
    ]);
    expect(refused.textContent).toBe("Someone else is typing. Try again.");
  });

  it("names a refusal that is not a wait without inventing one", async () => {
    const { refusalText } = await import("./TerminalOwnerCursor");

    expect([
      refusalText(
        'session_held: pty 1 is being typed on by "iPad" (connection 4); retry_after_ms=9',
      ),
      refusalText("terminal_take: pty 1 is not attached by this connection"),
    ]).toEqual([
      "iPad is typing. Try again.",
      "Could not take control. Try again.",
    ]);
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
