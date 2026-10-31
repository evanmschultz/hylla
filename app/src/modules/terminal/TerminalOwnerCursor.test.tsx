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
import { DesktopIpc } from "./terminalBoundary.test-support";

/** The desktop's answer to each command, across IPC. */
const invoke = vi.fn(async (_cmd: string, _args?: unknown) => null as unknown);
const ipc = new DesktopIpc().install();
ipc.answer = (cmd, args) => invoke(cmd, args);

const OWNER_EVENT = "hylla:terminal-owner";
/** The desktop's word on who owns a terminal, as it emits it. */
const emit = (event: { payload: unknown }) =>
  ipc.emit(OWNER_EVENT, event.payload);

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
  await vi.waitFor(() => expect(ipc.listening(OWNER_EVENT)).toBeGreaterThan(0));
  return mod;
}

/**
 * Says a refused keystroke on `PTY` until a cover takes it. The cover hears
 * refusals from an effect that runs after it is drawn; under load the scheduler
 * yields between the two, so the blur can be found before the cover listens.
 */
async function sayOnCover(refusal: string): Promise<void> {
  const { sayTypingRefused } = await import("./lib/terminalOwner");
  await vi.waitFor(() => expect(sayTypingRefused(PTY, refusal)).toBe(true));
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
   * Over the terminal the mark sat on the first line of its output. Where the
   * strip under the terminal offers a place beside the terminal's name, the
   * mark is drawn there and nothing is drawn over the terminal.
   */
  it("says so in the strip beside the terminal's name, not over the terminal", async () => {
    const { setTerminalOwnerSlot } = await import("./lib/keysSlot");
    const strip = document.createElement("div");
    document.body.append(strip);
    setTerminalOwnerSlot(strip);
    try {
      const mod = await import("./TerminalOwnerCursor");
      const { container } = render(
        <mod.TerminalOwnerCursor pty={PTY} onTap={() => {}} />,
      );
      emit({ payload: word(0, "this Mac") });

      const dot = await screen.findByTestId("terminal-owner-dot");
      expect([
        dot.textContent,
        dot.parentElement === strip,
        container.contains(dot),
        dot.className.includes("absolute"),
        dot.className.includes("pointer-events-none"),
      ]).toEqual(["Yours", true, false, false, true]);
    } finally {
      setTerminalOwnerSlot(null);
      strip.remove();
    }
  });

  /**
   * One strip serves every tab. A terminal that is not the one on screen
   * holding control too would put a second mark in it, about a terminal the
   * reader is not looking at.
   */
  it("a terminal that is not on screen puts nothing in the strip", async () => {
    const { setTerminalOwnerSlot } = await import("./lib/keysSlot");
    const strip = document.createElement("div");
    document.body.append(strip);
    setTerminalOwnerSlot(strip);
    try {
      const mod = await import("./TerminalOwnerCursor");
      render(
        <>
          <mod.TerminalOwnerCursor pty={PTY} inStrip={false} />
          <mod.TerminalOwnerCursor pty={PTY} />
        </>,
      );
      emit({ payload: word(0, "this Mac") });

      await screen.findByTestId("terminal-owner-dot");
      expect(screen.getAllByTestId("terminal-owner-dot")).toHaveLength(1);
      expect(strip.children).toHaveLength(1);
    } finally {
      setTerminalOwnerSlot(null);
      strip.remove();
    }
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
    fireEvent.click(blur);

    expect([afterKeys, takes()]).toEqual([0, [["terminal_take", { id: PTY }]]]);
  });

  /** A take the desktop refuses is shown, and the blur stays up. */
  it("says so when the desktop refuses the take", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") {
        throw 'session_held: pty 9 is being typed on by "this Mac" (connection 0); held_for=typing; retry_after_ms=300';
      }
      return null;
    });
    const tapped = vi.fn();
    await shown(tapped);
    emit({ payload: word(0, "this Mac") });
    emit({ payload: word(3) });
    const blur = await screen.findByTestId("terminal-owner-blur");

    fireEvent.click(blur);
    const refused = await screen.findByTestId("terminal-owner-refused");

    expect([
      refused.textContent,
      refused.getAttribute("role"),
      screen.queryByTestId("terminal-owner-blur") !== null,
      tapped.mock.calls.length,
    ]).toEqual(["Your computer is typing. Try again.", "alert", true, 1]);
  });

  /**
   * DL-686 item 1: a keystroke refused inside another device's opener hold is
   * said on this terminal's cover in the words a refused click gets; one about
   * another terminal is not this cover's to say.
   */
  it("says a refused keystroke on its own terminal's cover, and only there", async () => {
    await shown();
    emit({ payload: word(3) });
    await screen.findByTestId("terminal-owner-blur");
    const { sayTypingRefused } = await import("./lib/terminalOwner");
    const refusal = (pty: number, device: string) =>
      `session_held: pty ${pty} was just opened by "${device}" (connection 3); held_for=opened; retry_after_ms=900`;

    await sayOnCover(refusal(PTY, "iPhone"));
    const here = (await screen.findByTestId("terminal-owner-refused"))
      .textContent;
    // Said to a cover that is listening, so a false here is this cover's own.
    const elsewhere = sayTypingRefused(PTY + 1, refusal(PTY + 1, "iPad"));

    expect([
      here,
      elsewhere,
      screen.queryByTestId("terminal-owner-refused")?.textContent,
    ]).toEqual([
      "iPhone just opened this terminal. Try again.",
      false,
      "iPhone just opened this terminal. Try again.",
    ]);
  });

  /**
   * With no cover up there is nothing here to say a refused keystroke on, so
   * the cover leaves it to the pane: it takes no refusal once its cover goes.
   */
  it("takes no refused keystroke once its cover is down", async () => {
    await shown();
    emit({ payload: word(3) });
    await screen.findByTestId("terminal-owner-blur");
    const { sayTypingRefused } = await import("./lib/terminalOwner");
    const refusal = `session_held: pty ${PTY} was just opened by "iPhone" (connection 3); held_for=opened; retry_after_ms=900`;
    await sayOnCover(refusal);

    emit({ payload: word(null) });
    await vi.waitFor(() =>
      expect(screen.queryByTestId("terminal-owner-blur")).toBeNull(),
    );
    await vi.waitFor(() => expect(sayTypingRefused(PTY, refusal)).toBe(false));

    expect(screen.queryByTestId("terminal-owner-refused")).toBeNull();
  });

  /**
   * A typing refusal is true only while its hold lasts: once the desktop's
   * `retry_after_ms` has passed, the same tap or keystroke goes through, so a
   * line still saying "Try again." over a free terminal is false.
   */
  it("takes a typing refusal down when the hold it names is over", async () => {
    await shown();
    emit({ payload: word(3) });
    await screen.findByTestId("terminal-owner-blur");
    await sayOnCover(
      `session_held: pty ${PTY} is being typed on by "iPhone" (connection 3); held_for=typing; retry_after_ms=150`,
    );
    const typed = (await screen.findByTestId("terminal-owner-refused"))
      .textContent;
    await vi.waitFor(
      () => expect(screen.queryByTestId("terminal-owner-refused")).toBeNull(),
      { timeout: 2_000 },
    );

    expect(typed).toBe("iPhone is typing. Try again.");
  });

  /**
   * An opener's hold is shorter than a person reads. Its words stay until the
   * person acts again, or until the cover goes: read in time, never gone
   * before the eye reaches them (Rule Zero).
   */
  it("keeps an 'opened' refusal past its hold, until the person's next act", async () => {
    let answer = `session_held: pty ${PTY} was just opened by "iPhone" (connection 3); held_for=opened; retry_after_ms=150`;
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") throw answer;
      return null;
    });
    await shown();
    emit({ payload: word(3) });
    const blur = await screen.findByTestId("terminal-owner-blur");

    fireEvent.click(blur);
    await screen.findByTestId("terminal-owner-refused");
    // Three times the hold: the words still stand.
    await new Promise((r) => setTimeout(r, 450));
    const afterHold =
      screen.queryByTestId("terminal-owner-refused")?.textContent ?? null;
    // The next act answers for itself: here the computer is typing now.
    answer = `session_held: pty ${PTY} is being typed on by "iPhone" (connection 3); held_for=typing; retry_after_ms=150`;
    fireEvent.click(blur);
    await vi.waitFor(() =>
      expect(screen.queryByTestId("terminal-owner-refused")?.textContent).toBe(
        "iPhone is typing. Try again.",
      ),
    );
    await vi.waitFor(
      () => expect(screen.queryByTestId("terminal-owner-refused")).toBeNull(),
      { timeout: 2_000 },
    );

    expect(afterHold).toBe("iPhone just opened this terminal. Try again.");
  });

  /** The words about a cover go with it: no cover, nothing to stand on. */
  it("takes an 'opened' refusal down when the cover goes", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") {
        throw `session_held: pty ${PTY} was just opened by "iPhone" (connection 3); held_for=opened; retry_after_ms=150`;
      }
      return null;
    });
    const standing = await import("./lib/heldRefusal");
    await shown();
    emit({ payload: word(3) });
    fireEvent.click(await screen.findByTestId("terminal-owner-blur"));
    await screen.findByTestId("terminal-owner-refused");

    emit({ payload: word(null) });
    await vi.waitFor(() =>
      expect(screen.queryByTestId("terminal-owner-blur")).toBeNull(),
    );
    const record = standing.heldRefusal(PTY);
    emit({ payload: word(3) });
    await screen.findByTestId("terminal-owner-blur");

    expect([record, screen.queryByTestId("terminal-owner-refused")]).toEqual([
      null,
      null,
    ]);
  });

  /**
   * Going to another tab or terminal is the person's next act: the words of an
   * opener's hold go then, though the pane left behind keeps its cover
   * mounted, hidden. Back on that terminal, they are not said again.
   */
  it("takes an 'opened' refusal down when the person goes to another terminal", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") {
        throw `session_held: pty ${PTY} was just opened by "iPhone" (connection 3); held_for=opened; retry_after_ms=150`;
      }
      return null;
    });
    const standing = await import("./lib/heldRefusal");
    const mod = await import("./TerminalOwnerCursor");
    const pane = (onScreen: boolean) => (
      <div>
        <textarea data-testid="terminal-input" />
        <mod.TerminalOwnerCursor pty={PTY} inStrip={onScreen} />
      </div>
    );
    const { rerender } = render(pane(true));
    await vi.waitFor(() =>
      expect(ipc.listening(OWNER_EVENT)).toBeGreaterThan(0),
    );
    emit({ payload: word(3) });
    fireEvent.click(await screen.findByTestId("terminal-owner-blur"));
    const said = (await screen.findByTestId("terminal-owner-refused"))
      .textContent;

    rerender(pane(false));
    const away = [
      standing.heldRefusal(PTY),
      screen.queryByTestId("terminal-owner-blur") !== null,
      screen.queryByTestId("terminal-owner-refused"),
    ];
    rerender(pane(true));

    expect([
      said,
      ...away,
      screen.queryByTestId("terminal-owner-refused"),
    ]).toEqual([
      "iPhone just opened this terminal. Try again.",
      null,
      true,
      null,
      null,
    ]);
  });

  /**
   * A tap refused while the computer types is true for as long as the computer
   * goes on typing: each of its keystrokes renews the hold past the wait the
   * refusal first named. The words stay while that burst lasts, and go once it
   * is over, as the hold does.
   */
  it("keeps a typing refusal while the typist's burst goes on, and takes it down after", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") {
        throw `session_held: pty ${PTY} is being typed on by "this Mac" (connection 0); held_for=typing; retry_after_ms=150`;
      }
      return null;
    });
    const owner = await import("./lib/terminalOwner");
    // This view as a phone: the computer's own connection is another's.
    owner.rememberMyConnection(5);
    await shown();
    const typing = { ...word(0, "this Mac"), holdMs: 300 };
    emit({ payload: typing });
    const blur = await screen.findByTestId("terminal-owner-blur");

    fireEvent.click(blur);
    await screen.findByTestId("terminal-owner-refused");
    // The computer goes on typing: a renewal every 100 ms, for 600 ms.
    const during: (string | null)[] = [];
    for (let i = 0; i < 6; i++) {
      await new Promise((r) => setTimeout(r, 100));
      emit({ payload: typing });
      during.push(
        screen.queryByTestId("terminal-owner-refused")?.textContent ?? null,
      );
    }
    await vi.waitFor(
      () => expect(screen.queryByTestId("terminal-owner-refused")).toBeNull(),
      { timeout: 2_000 },
    );

    expect(during).toEqual(
      Array(6).fill("Your computer is typing. Try again."),
    );
  });

  /**
   * Under load a renewal can land later than the hold it renews, or not at
   * all. The words still stand while the typist types: when the clock runs out
   * the computer is asked where the terminal stands NOW, and the words go only
   * once it says the burst is over.
   */
  it("keeps a typing refusal while the typist types, however late its renewals land", async () => {
    const typing = (busy: boolean) => ({
      ...word(0, "this Mac"),
      holder: busy ? { device: "this Mac", connection: 0 } : null,
      holdMs: 150,
    });
    let busy = true;
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") {
        throw `session_held: pty ${PTY} is being typed on by "this Mac" (connection 0); held_for=typing; retry_after_ms=150`;
      }
      if (cmd === "terminal_owner") return typing(busy);
      return null;
    });
    const owner = await import("./lib/terminalOwner");
    owner.rememberMyConnection(5);
    await shown();
    emit({ payload: typing(true) });
    const blur = await screen.findByTestId("terminal-owner-blur");

    fireEvent.click(blur);
    await screen.findByTestId("terminal-owner-refused");
    // No renewal reaches this view: four holds pass with the typist typing.
    await new Promise((r) => setTimeout(r, 600));
    const during =
      screen.queryByTestId("terminal-owner-refused")?.textContent ?? null;
    busy = false;
    await vi.waitFor(
      () => expect(screen.queryByTestId("terminal-owner-refused")).toBeNull(),
      { timeout: 2_000 },
    );

    expect(during).toBe("Your computer is typing. Try again.");
  });

  /**
   * A tap the computer is sure to refuse raises no keyboard: the other device
   * is typing now, so nothing this one types would go in. A tap on a terminal
   * nobody is typing in raises it at once, as before; and a tap refused that
   * the phone could not foresee puts the keyboard away again.
   */
  describe("the phone's keyboard on a tap", () => {
    async function phoneCover(onTap: () => void, onLose: () => void) {
      const owner = await import("./lib/terminalOwner");
      owner.rememberMyConnection(5);
      const mod = await import("./TerminalOwnerCursor");
      const { CoverOnTouch } = await import("./TerminalCover");
      render(
        <CoverOnTouch.Provider value={{ reading: false }}>
          <mod.TerminalOwnerCursor pty={PTY} onTap={onTap} onLose={onLose} />
        </CoverOnTouch.Provider>,
      );
      await vi.waitFor(() =>
        expect(ipc.listening(OWNER_EVENT)).toBeGreaterThan(0),
      );
    }
    const refuseTakes = () =>
      invoke.mockImplementation(async (cmd: string) => {
        if (cmd === "terminal_take") {
          throw `session_held: pty ${PTY} is being typed on by "this Mac" (connection 0); held_for=typing; retry_after_ms=400`;
        }
        return null;
      });

    it("stays down for a tap while the computer types", async () => {
      refuseTakes();
      const tapped = vi.fn();
      await phoneCover(tapped, vi.fn());
      emit({ payload: { ...word(0, "this Mac"), holdMs: 60_000 } });

      fireEvent.click(await screen.findByTestId("terminal-owner-blur"));
      const refused = await screen.findByTestId("terminal-owner-refused");

      expect([
        tapped.mock.calls.length,
        takes().length,
        refused.textContent,
      ]).toEqual([0, 1, "Your computer is typing. Try again."]);
    });

    it("comes up for a tap when nobody is typing", async () => {
      const tapped = vi.fn();
      await phoneCover(tapped, vi.fn());
      emit({ payload: { ...word(0, "this Mac"), holder: null } });

      fireEvent.click(await screen.findByTestId("terminal-owner-blur"));

      expect([tapped.mock.calls.length, takes().length]).toEqual([1, 1]);
    });

    it("goes away again for a tap refused that nothing foretold", async () => {
      refuseTakes();
      const tapped = vi.fn();
      const lost = vi.fn();
      await phoneCover(tapped, lost);
      emit({ payload: { ...word(0, "this Mac"), holder: null } });

      fireEvent.click(await screen.findByTestId("terminal-owner-blur"));
      await screen.findByTestId("terminal-owner-refused");

      expect([tapped.mock.calls.length, lost.mock.calls.length]).toEqual([
        1, 1,
      ]);
    });
  });

  /**
   * DL-685 item 1: a click on the desktop's terminal inside a phone's opener
   * hold is refused with the true words, even when it lands before the cover
   * is up (the owner word still on its way). The click asks the computer as a
   * click on the cover does, and the cover that comes up says the refusal.
   */
  it("refuses a desktop click that lands before the cover, and the cover says why", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") {
        throw `session_held: pty ${PTY} was just opened by "iPhone" (connection 3); held_for=opened; retry_after_ms=900`;
      }
      return null;
    });
    const mod = await import("./TerminalOwnerCursor");
    const surface = { current: null as HTMLDivElement | null };
    render(
      <div ref={surface} data-testid="pane">
        <mod.TerminalOwnerCursor
          pty={PTY}
          surface={surface}
          live={[{ connection: 3, deviceId: "d", label: "iPhone" }]}
        />
      </div>,
    );
    await vi.waitFor(() =>
      expect(ipc.listening(OWNER_EVENT)).toBeGreaterThan(0),
    );

    fireEvent.pointerDown(screen.getByTestId("pane"));
    await vi.waitFor(() => expect(takes()).toHaveLength(1));
    emit({ payload: word(3) });
    const refused = await screen.findByTestId("terminal-owner-refused");

    expect(refused.textContent).toBe(
      "iPhone just opened this terminal. Try again.",
    );
    (await import("./lib/heldRefusal")).clearHeldRefusal(PTY);
  });

  /**
   * With no other device on the link, a click on the desktop's own terminal is
   * just a click: nobody else can hold it, so the computer is not asked.
   */
  it("asks nothing of a desktop click while no device is on the link", async () => {
    const mod = await import("./TerminalOwnerCursor");
    const surface = { current: null as HTMLDivElement | null };
    render(
      <div ref={surface} data-testid="pane">
        <mod.TerminalOwnerCursor pty={PTY} surface={surface} live={[]} />
      </div>,
    );
    await vi.waitFor(() =>
      expect(ipc.listening(OWNER_EVENT)).toBeGreaterThan(0),
    );

    fireEvent.pointerDown(screen.getByTestId("pane"));
    await new Promise((r) => setTimeout(r, 50));

    expect(takes()).toEqual([]);
  });

  /**
   * The cover and the band above it say one refusal: the one standing on the
   * terminal, with one clock. Typing the band says was not sent shows on the
   * cover in the same words, a refused tap is the band's too, and both go
   * together when the refusal stops being true.
   */
  it("says the terminal's one standing refusal, as the band does", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") {
        throw `session_held: pty ${PTY} was just opened by "iPad" (connection 4); held_for=opened; retry_after_ms=60000`;
      }
      return null;
    });
    await shown();
    emit({ payload: word(3) });
    const blur = await screen.findByTestId("terminal-owner-blur");
    const standing = await import("./lib/heldRefusal");

    // Said by the phone's held typing, not by this cover.
    standing.sayHeldRefusal(PTY, "iPhone is typing. Try again.", 60_000);
    const fromTyping = (await screen.findByTestId("terminal-owner-refused"))
      .textContent;
    standing.clearHeldRefusal(PTY);
    await vi.waitFor(() =>
      expect(screen.queryByTestId("terminal-owner-refused")).toBeNull(),
    );
    fireEvent.click(blur);
    await vi.waitFor(() =>
      expect(screen.queryByTestId("terminal-owner-refused")?.textContent).toBe(
        "iPad just opened this terminal. Try again.",
      ),
    );

    expect([fromTyping, standing.heldRefusal(PTY)]).toEqual([
      "iPhone is typing. Try again.",
      "iPad just opened this terminal. Try again.",
    ]);
    standing.clearHeldRefusal(PTY);
  });

  /**
   * DL-685 item 4: the computer has one name on every line a person reads —
   * the list, the cover and a refusal — its own name once it has said it.
   */
  it("names the computer by its own name on the cover, a refusal and a list row alike", async () => {
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "desktop_name" ? "Evans-MacBook-Pro" : null,
    );
    const names = await import("./lib/desktopName");
    await names.desktopName();
    const owner = await import("./lib/terminalOwner");
    // This view as a phone: the computer's own connection is another's.
    owner.rememberMyConnection(5);
    const { refusalText } = await shown();
    emit({ payload: word(0, "this Mac") });
    const blur = await screen.findByTestId("terminal-owner-blur");
    const { glanceWords } = await import("@/modules/sidebar/SessionWord");

    expect([
      blur.textContent,
      refusalText(
        'session_held: pty 9 was just opened by "this Mac" (connection 0); held_for=opened; retry_after_ms=300',
      ),
      glanceWords({ kind: "theirs", device: null, typing: false }, null),
      names.runsOn(null),
    ]).toEqual([
      "Evans-MacBook-Pro has control.Click or type to take control.",
      "Evans-MacBook-Pro just opened this terminal. Try again.",
      "Evans-MacBook-Pro has control",
      "on Evans-MacBook-Pro",
    ]);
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
        throw `session_held: pty ${PTY} is being typed on by ${JSON.stringify(own)} (connection 4); held_for=typing; retry_after_ms=300`;
      }
      return null;
    });
    await shown();
    emit({ payload: word(4, own) });
    const blur = await screen.findByTestId("terminal-owner-blur");

    fireEvent.click(blur);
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
        'session_held: pty 1 is being typed on by "iPad" (connection 4); held_for=typing; retry_after_ms=9',
      ),
      refusalText("terminal_take: pty 1 is not attached by this connection"),
    ]).toEqual([
      "iPad is typing. Try again.",
      "Could not take control. Try again.",
    ]);
  });

  /**
   * Inside the hold of the device that just opened a terminal nobody has
   * typed, so the refusal says the terminal was just opened there. The reason
   * is the desktop's `held_for` field, never read from the words around it.
   */
  it("says a terminal was just opened, not typed in, inside its opener's hold", async () => {
    const { thisDevice } = await import("@/modules/sidebar/lib/desktopSession");
    const { refusalText } = await import("./TerminalOwnerCursor");
    const held = (device: string, why: string) =>
      `session_held: pty 1 was just opened by ${JSON.stringify(device)} (connection 4); held_for=${why}; retry_after_ms=380`;

    expect([
      refusalText(held("this Mac", "opened")),
      refusalText(held("iPad", "opened")),
      refusalText(held(thisDevice(), "opened")),
      // The field decides, whatever the words say.
      refusalText(held("iPad", "typing")),
      // A reason this app does not know is no reason it may guess at.
      refusalText(held("iPad", "napping")),
    ]).toEqual([
      "Your computer just opened this terminal. Try again.",
      "iPad just opened this terminal. Try again.",
      "Someone else just opened this terminal. Try again.",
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

  /**
   * Control is the terminal's, kept by the daemon (DL-660): a phone that was
   * killed still has it until a person here types or clicks. The desktop says
   * so, and says the phone is away, rather than drawing no holder at all.
   */
  it("keeps saying an away phone has control, and that it is not connected", async () => {
    const mod = await import("./TerminalOwnerCursor");
    const { rerender } = render(
      <mod.TerminalOwnerCursor
        pty={PTY}
        live={[{ connection: 3, deviceId: "d", label: "iPhone" }]}
      />,
    );
    await vi.waitFor(() =>
      expect(ipc.listening(OWNER_EVENT)).toBeGreaterThan(0),
    );
    emit({ payload: word(3) });
    const onLink = (await screen.findByTestId("terminal-owner-blur"))
      .textContent;

    rerender(<mod.TerminalOwnerCursor pty={PTY} live={[]} />);
    const away = screen.getByTestId("terminal-owner-blur").textContent;

    expect([onLink, away]).toEqual([
      "iPhone has control.Click or type to take control.",
      "iPhone has control · not connected.Click or type to take control.",
    ]);
  });

  /** A terminal no other device has used, with none on the link, is unmarked. */
  it("marks nothing of its own control while no device is on the link", async () => {
    const mod = await import("./TerminalOwnerCursor");
    render(<mod.TerminalOwnerCursor pty={PTY} live={[]} />);
    await vi.waitFor(() =>
      expect(ipc.listening(OWNER_EVENT)).toBeGreaterThan(0),
    );
    emit({ payload: word(0, "this Mac") });
    // The same word with a device on the link draws the dot, so a read too
    // early to see it would prove nothing.
    await new Promise((r) => setTimeout(r, 50));

    expect([
      screen.queryByTestId("terminal-owner-dot"),
      screen.queryByTestId("terminal-owner-blur"),
    ]).toEqual([null, null]);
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

/**
 * The blur is read by a screen reader and by a dyslexic reader, and it must
 * never take focus: on iOS a focus made during the tap raises the keyboard,
 * and the keyboard belongs to the terminal beneath.
 */
describe("the ownership blur, for assistive tech", () => {
  // jsdom computes no layout or colour, so these cannot be judged here: the
  // e2e axe run in a real browser owns them.
  const NEEDS_A_BROWSER = ["color-contrast", "link-in-text-block"];

  async function blurShown(onTap?: () => void): Promise<HTMLElement> {
    await shown(onTap);
    emit({ payload: word(3) });
    return screen.findByTestId("terminal-owner-blur");
  }

  it("is announced politely, saying who has it and how to take it", async () => {
    const blur = await blurShown();
    const words = blur.querySelector('[data-testid="terminal-cover-words"]');
    const lines = Array.from(words?.children ?? [], (c) => c.textContent ?? "");

    expect([
      blur.getAttribute("role"),
      blur.getAttribute("aria-live"),
      lines,
      lines.every((l) => l.split(" ").length <= 6),
    ]).toEqual([
      "status",
      "polite",
      ["iPhone has control.", "Click or type to take control."],
      true,
    ]);
  });

  it("tells a phone reader to tap, not to click", async () => {
    vi.stubEnv("MODE", "mobile");
    try {
      const blur = await blurShown();
      expect(blur.textContent).toBe("iPhone has control.Tap to take control.");
    } finally {
      vi.unstubAllEnvs();
    }
  });

  // A finger driving the grid decides the word, not which build drew it.
  it("tells a reader on a touch-driven terminal to tap, in any build", async () => {
    const mod = await import("./TerminalOwnerCursor");
    const { CoverOnTouch } = await import("./TerminalCover");
    render(
      <CoverOnTouch.Provider value={{ reading: false }}>
        <mod.TerminalOwnerCursor pty={PTY} />
      </CoverOnTouch.Provider>,
    );
    await vi.waitFor(() =>
      expect(ipc.listening(OWNER_EVENT)).toBeGreaterThan(0),
    );
    emit({ payload: word(3) });

    const blur = await screen.findByTestId("terminal-owner-blur");
    expect(blur.textContent).toBe("iPhone has control.Tap to take control.");
  });

  // The mouse press is cancelled, which is what keeps focus off the blur. The
  // pointer press is NOT: on iOS a cancelled pointerdown cancels the tap's
  // click, and the click is the only place a focus raises the keyboard.
  it("cannot take focus, by keyboard, by script, or by a press", async () => {
    const blur = await blurShown();
    const input = screen.getByTestId("terminal-input");
    input.focus();

    blur.focus();
    const afterScript = document.activeElement === input;
    const pointer = fireEvent.pointerDown(blur);
    const mouse = fireEvent.mouseDown(blur);

    expect([
      afterScript,
      blur.hasAttribute("tabindex"),
      blur.querySelector("button, a[href], input, [tabindex]"),
      pointer,
      mouse,
      document.activeElement === input,
    ]).toEqual([true, false, null, true, false, true]);
  });

  /**
   * ONE TAP TAKES CONTROL AND RAISES THE KEYBOARD. Measured on the iPhone
   * simulator: a `focus()` made on the press moves DOM focus but raises no
   * keyboard, and the click that follows then finds the field already focused,
   * so it raises nothing either; only a second tap brought the keyboard. No
   * browser here draws the iOS keyboard, so this locks the two things the
   * keyboard turned out to depend on: nothing is focused or taken on the press,
   * and the click's focus is a real focus change even when the terminal already
   * held focus.
   */
  it("focuses and takes on the tap's click, never on the press", async () => {
    const tapped = vi.fn();
    const blur = await blurShown(tapped);

    fireEvent.pointerDown(blur);
    fireEvent.pointerUp(blur);
    const onPress = [tapped.mock.calls.length, takes().length];
    fireEvent.click(blur);

    expect([onPress, tapped.mock.calls.length, takes().length]).toEqual([
      [0, 0],
      1,
      1,
    ]);
  });

  it("gives focus afresh, even to a terminal that already holds it", async () => {
    const blur = await blurShown(() =>
      screen.getByTestId("terminal-input").focus(),
    );
    const terminal = screen.getByTestId("terminal-input");
    terminal.focus();
    const focusings: string[] = [];
    terminal.addEventListener("blur", () => focusings.push("blur"));
    terminal.addEventListener("focus", () => focusings.push("focus"));

    fireEvent.click(blur);

    expect([focusings, document.activeElement === terminal]).toEqual([
      ["blur", "focus"],
      true,
    ]);
  });

  it("leaves the terminal beneath reachable, and a tap hands it focus", async () => {
    const blur = await blurShown(() =>
      screen.getByTestId("terminal-input").focus(),
    );
    const terminal = screen.getByTestId("terminal-input");

    fireEvent.click(blur);

    expect([
      terminal.closest("[aria-hidden='true'], [inert]"),
      document.querySelector("[aria-modal='true']"),
      document.activeElement === terminal,
    ]).toEqual([null, null, true]);
  });

  it("passes every axe rule jsdom can judge, including a refusal", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "terminal_take") throw "terminal_take: not attached";
      return null;
    });
    const blur = await blurShown();
    fireEvent.click(blur);
    await screen.findByTestId("terminal-owner-refused");
    const axe = (await import("axe-core")).default;

    const result = await axe.run(blur, {
      rules: Object.fromEntries(
        NEEDS_A_BROWSER.map((id) => [id, { enabled: false }]),
      ),
    });

    expect({
      violations: result.violations.map((v) => `${v.id}: ${v.help}`),
      incomplete: result.incomplete.map((v) => v.id),
      judged: result.passes.map((p) => p.id).includes("aria-allowed-role"),
    }).toEqual({ violations: [], incomplete: [], judged: true });
  });
});
