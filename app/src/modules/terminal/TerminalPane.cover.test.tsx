// @vitest-environment jsdom

import { setLinkStatus } from "@/lib/remote/linkStatus";
import { createEvent, fireEvent } from "@testing-library/dom";
import { act, cleanup, render, screen } from "@testing-library/react";
import { Terminal } from "@xterm/xterm";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import type { RemoteTarget } from "./lib/remote-bridge";

const ROW = 20;
const PTY = 7;

const world = vi.hoisted(() => ({
  term: null as import("@xterm/xterm").Terminal | null,
  cut: false,
  phone: false,
}));

// The desktop's side of the link is the boundary: every word about who holds
// the terminal arrives through these two.
const invoke = vi.fn(async (_cmd: string, _args?: unknown) => null as unknown);
type Handler = (event: { payload: unknown }) => void;
let emit: Handler = () => {};
// By name too: a pane that also watches the phone link listens more than once.
const listeners = new Map<string, Handler>();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invoke(cmd, args),
  transformCallback: () => 1,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, fn: Handler) => {
    emit = fn;
    listeners.set(event, fn);
    return () => {};
  },
}));

vi.mock("@/modules/theme", () => ({
  useTheme: () => ({
    resolvedMode: "light",
    effectiveThemeId: "t",
    customThemes: [],
  }),
}));
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => world.phone,
}));
vi.mock("./block/BlockOverlay", () => ({ BlockOverlay: () => null }));
vi.mock("./block/BlockWatermark", () => ({ BlockWatermark: () => null }));
// The renderer's measured row: an unopened xterm has drawn none.
vi.mock("./lib/mirrorFit", async (actual) => ({
  ...(await actual<typeof import("./lib/mirrorFit")>()),
  drawnRowHeight: () => ROW,
}));
vi.mock("./lib/rendererPool", () => ({
  getLiveSlotForLeaf: () => (world.term ? { term: world.term } : null),
}));
vi.mock("./lib/useTerminalSession", () => ({
  leafReplayCut: () => world.cut,
  subscribeReplayCut: () => () => {},
  ptyIdForLeaf: () => PTY,
  subscribePtyId: () => () => {},
  reportRemoteScreen: () => {},
  focusLeafInput: () => {},
  submitToLeaf: () => {},
  useTerminalSession: () => ({
    applyTheme: () => {},
    write: () => {},
    focus: () => {},
    getBuffer: () => null,
    getSelection: () => null,
    blockMode: "raw",
  }),
}));

function write(term: Terminal, data: string): Promise<void> {
  return new Promise((done) => term.write(data, done));
}

/** A real terminal holding `lines` lines, as a replay or live output leaves it. */
async function terminalWith(lines: number, scrollback = 1000) {
  const term = new Terminal({ rows: 10, cols: 40, scrollback });
  await write(
    term,
    Array.from({ length: lines }, (_, i) => `line ${i}`).join("\r\n"),
  );
  return term;
}

async function mirrored(
  connection: unknown = { state: "attached", on: () => () => {} },
) {
  const { TerminalPane } = await import("./TerminalPane");
  const remote = { sessionId: PTY, connection } as unknown as RemoteTarget;
  const { container } = render(
    <TerminalPane leafId={1} visible remote={remote} />,
  );
  const scroller = container.querySelector(
    "[data-mirror-scroll]",
  ) as HTMLElement;
  // A browser holds a pane at its top this way; jsdom keeps no scroll at all.
  let top = 0;
  Object.defineProperty(scroller, "scrollTop", {
    get: () => top,
    set: (v: number) => {
      top = Math.max(0, v);
    },
  });
  return scroller;
}

/** Another device takes the terminal, so this pane is covered. */
async function heldElsewhere(): Promise<HTMLElement> {
  await vi.waitFor(() => expect(typeof emit).toBe("function"));
  act(() => {
    emit({
      payload: {
        pty: PTY,
        holder: null,
        holdMs: 400,
        owner: { device: "this Mac", connection: 3 },
      },
    });
  });
  return screen.findByTestId("terminal-owner-blur");
}

const finger = (y: number) => ({ touches: [{ clientX: 200, clientY: y }] });

function takes(): unknown[][] {
  return invoke.mock.calls.filter((c) => c[0] === "terminal_take");
}

beforeAll(async () => {
  // jsdom lays nothing out, so it has no observer of layout to offer.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  await import("./TerminalPane");
}, 60_000);

beforeEach(() => {
  emit = () => {};
  listeners.clear();
  invoke.mockReset();
  invoke.mockImplementation(async () => null);
});

afterEach(() => {
  cleanup();
  world.term?.dispose();
  world.term = null;
  world.cut = false;
  world.phone = false;
  setLinkStatus("live");
});

/**
 * Seen on a simulator: with the other side in control, the cover over the
 * terminal took every touch, so the history could not be read until a tap
 * took control and resized the program. The cover asks who should type; it
 * must not stop anyone reading.
 */
describe("the cover over a terminal the phone does not control", () => {
  it("lets a drag on it scroll the terminal's history", async () => {
    world.term = await terminalWith(200);
    const bottom = world.term.buffer.active.viewportY;
    await mirrored();
    const cover = await heldElsewhere();

    fireEvent.touchStart(cover, finger(100));
    fireEvent.touchMove(cover, finger(150));
    fireEvent.touchMove(cover, finger(100 + 5 * ROW));
    fireEvent.touchEnd(cover, { touches: [] });

    expect(bottom - world.term.buffer.active.viewportY).toBe(5);
  });

  // A drag ending on the cover must not also be read as the tap that takes
  // control: cancelling the lift is what keeps the browser from making a click.
  it("does not let a drag end as a tap", async () => {
    world.term = await terminalWith(200);
    await mirrored();
    const cover = await heldElsewhere();

    fireEvent.touchStart(cover, finger(100));
    fireEvent.touchMove(cover, finger(100 + 5 * ROW));
    const clicks = fireEvent.touchEnd(cover, { touches: [] });

    expect(clicks).toBe(false);
  });
});

/**
 * Seen on a simulator: the desktop took the terminal back and the phone's
 * keyboard stayed up, over a terminal it could no longer type into.
 */
describe("control leaving this phone", () => {
  /** Who holds the terminal, as the desktop says it. */
  function ownerIs(connection: number) {
    act(() => {
      emit({
        payload: {
          pty: PTY,
          holder: null,
          holdMs: 400,
          owner: { device: "iPhone", connection },
        },
      });
    });
  }

  it("puts the keyboard away when another device takes the terminal", async () => {
    const { rememberMyConnection, DESKTOP_CONNECTION } = await import(
      "./lib/terminalOwner"
    );
    rememberMyConnection(5);
    try {
      world.term = await terminalWith(20);
      const scroller = await mirrored();
      await vi.waitFor(() => expect(typeof emit).toBe("function"));
      ownerIs(5);
      await screen.findByTestId("terminal-owner-dot");
      // The terminal's input, where the phone was typing.
      const field = document.createElement("textarea");
      scroller.lastElementChild?.append(field);
      field.focus();
      expect(document.activeElement).toBe(field);

      ownerIs(DESKTOP_CONNECTION);
      await screen.findByTestId("terminal-owner-blur");

      await vi.waitFor(() => expect(document.activeElement).not.toBe(field));
    } finally {
      rememberMyConnection(DESKTOP_CONNECTION);
    }
  });

  it("puts the keyboard away when another device takes the phone's own terminal", async () => {
    const { rememberMyConnection, DESKTOP_CONNECTION, TERMINAL_OWNER_EVENT } =
      await import("./lib/terminalOwner");
    const { REMOTE_CONNECTIONS_EVENT } = await import("@/lib/remote/phoneLink");
    world.phone = true;
    // The cursor is drawn only while another device is on the link.
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "remote_connections"
        ? [{ connection: 3, deviceId: "mac", label: "Mac" }]
        : null,
    );
    rememberMyConnection(5);
    try {
      world.term = await terminalWith(20);
      const { TerminalPane } = await import("./TerminalPane");
      const { container } = render(<TerminalPane leafId={2} visible />);
      await vi.waitFor(() =>
        expect(listeners.has(REMOTE_CONNECTIONS_EVENT)).toBe(true),
      );
      await vi.waitFor(() =>
        expect(listeners.has(TERMINAL_OWNER_EVENT)).toBe(true),
      );
      const owner = (connection: number) =>
        act(() => {
          listeners.get(TERMINAL_OWNER_EVENT)?.({
            payload: {
              pty: PTY,
              holder: null,
              holdMs: 400,
              owner: { device: "iPhone", connection },
            },
          });
        });
      owner(5);
      await screen.findByTestId("terminal-owner-dot");
      // The terminal's input, where the phone was typing.
      const scroller = container.querySelector(
        "[data-phone-scroll]",
      ) as HTMLElement;
      const field = document.createElement("textarea");
      scroller.append(field);
      field.focus();
      expect(document.activeElement).toBe(field);

      owner(DESKTOP_CONNECTION);
      await screen.findByTestId("terminal-owner-blur");

      await vi.waitFor(() => expect(document.activeElement).not.toBe(field));
    } finally {
      rememberMyConnection(DESKTOP_CONNECTION);
    }
  });

  it("leaves focus alone outside the terminal", async () => {
    const { rememberMyConnection, DESKTOP_CONNECTION } = await import(
      "./lib/terminalOwner"
    );
    rememberMyConnection(5);
    const elsewhere = document.createElement("input");
    document.body.append(elsewhere);
    try {
      world.term = await terminalWith(20);
      await mirrored();
      await vi.waitFor(() => expect(typeof emit).toBe("function"));
      ownerIs(5);
      await screen.findByTestId("terminal-owner-dot");
      elsewhere.focus();

      ownerIs(DESKTOP_CONNECTION);
      await screen.findByTestId("terminal-owner-blur");

      expect(document.activeElement).toBe(elsewhere);
    } finally {
      elsewhere.remove();
      rememberMyConnection(DESKTOP_CONNECTION);
    }
  });
});

/**
 * Seen on a simulator: the note sat over the three oldest rows, and a reader
 * at the top could not move further, so those rows could never be read.
 */
describe("the note at the top of a cut history", () => {
  it("is shown in the scroll ahead of the grid, never over its rows", async () => {
    world.cut = true;
    world.term = await terminalWith(200);
    world.term.scrollToTop();
    const scroller = await mirrored();

    const note = await screen.findByTestId("history-top-note");

    expect(note.parentElement).toBe(scroller);
    expect(scroller.firstElementChild).toBe(note);
  });

  /**
   * Seen on a simulator: at the top of a cut history the "has control" bar was
   * drawn over the note, so neither could be read. A cover starts where the
   * note ends, and follows it as the pane scrolls it away.
   */
  it("is never under a cover: the cover starts where the note ends", async () => {
    world.cut = true;
    world.term = await terminalWith(200);
    world.term.scrollToTop();
    const scroller = await mirrored();
    const cover = await heldElsewhere();
    const note = await screen.findByTestId("history-top-note");
    const surface = scroller.parentElement as HTMLElement;
    // jsdom lays nothing out: the note says its own height.
    Object.defineProperty(note, "offsetHeight", { value: 48 });

    const { COVER_TOP_VAR } = await import("./TerminalCover");
    const top = () => surface.style.getPropertyValue(COVER_TOP_VAR);
    expect(cover.style.top).toBe(`var(${COVER_TOP_VAR}, 0px)`);
    act(() => {
      fireEvent.scroll(scroller);
    });
    await vi.waitFor(() => expect(top()).toBe("48px"));

    // Scrolled part of the way off the top: the cover follows its edge.
    scroller.scrollTop = 20;
    act(() => {
      fireEvent.scroll(scroller);
    });
    await vi.waitFor(() => expect(top()).toBe("28px"));

    // At the newest rows the note is gone, and the cover is the whole view.
    const term = world.term;
    act(() => term.scrollToBottom());
    await vi.waitFor(() =>
      expect(screen.queryByTestId("history-top-note")).toBeNull(),
    );
    expect(top()).toBe("");
  });

  it("is not shown at the newest rows", async () => {
    world.cut = true;
    world.term = await terminalWith(200);
    await mirrored();

    expect(screen.queryByTestId("history-top-note")).toBeNull();
  });

  // Taking control resizes the grid to this phone, and a resize moves no
  // scroll a reader made: a note checked only on scroll stayed up, false.
  it("is checked again when the grid is resized", async () => {
    world.cut = true;
    world.term = await terminalWith(200);
    world.term.scrollToTop();
    await mirrored();
    await screen.findByTestId("history-top-note");

    // Tall enough for every line: nothing is above the grid any more.
    const term = world.term;
    act(() => term.resize(40, 250));

    await vi.waitFor(() =>
      expect(screen.queryByTestId("history-top-note")).toBeNull(),
    );
  });
});

/**
 * A touch `t` ms into the gesture. Spaced out, a drag is slow enough to leave
 * no glide behind it, so the view stops where the finger lifts.
 */
function slow(
  el: HTMLElement,
  type: "touchStart" | "touchMove" | "touchEnd",
  y: number | null,
  t: number,
): boolean {
  const e = createEvent[type](el, y === null ? { touches: [] } : finger(y));
  Object.defineProperty(e, "timeStamp", { value: t });
  return fireEvent(el, e);
}

/** The blur and the wash: what makes a cover hide the rows under it. */
function washed(cover: HTMLElement): boolean {
  return /\bbackdrop-blur|\bbg-background\/\d+/.test(cover.className);
}

/** A stream that is away, so the "Not live" cover goes over the grid. */
function streamAway() {
  return {
    state: "attached",
    streaming: false,
    onStreaming: () => () => {},
    on: () => () => {},
  };
}

/**
 * DL-526: a reader dragging, or reading back in the history, sees the rows,
 * not a blur. What the cover says stays, as a bar along the top; at the live
 * bottom the whole cover is back.
 */
describe("a cover over history being read", () => {
  it("drops its blur and wash while a finger drags, keeping its words", async () => {
    // No history to move: the drag alone is what this reads.
    world.term = await terminalWith(5);
    await mirrored();
    const cover = await heldElsewhere();
    expect(washed(cover), "the cover at rest").toBe(true);

    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 160, 1000);

    await vi.waitFor(() => expect(washed(cover)).toBe(false));
    expect(cover.textContent).toContain("has control.");
    expect(cover.textContent).toContain("Tap to take control.");

    slow(cover, "touchEnd", null, 1000);
    // At the live bottom with the finger gone, the cover is whole again.
    await vi.waitFor(() => expect(washed(cover)).toBe(true));
  });

  it("stays a bar while the view is back in the history, and is whole at the bottom", async () => {
    world.term = await terminalWith(200);
    await mirrored();
    const cover = await heldElsewhere();

    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 150, 1000);
    slow(cover, "touchMove", 100 + 5 * ROW, 2000);
    slow(cover, "touchEnd", null, 2000);
    expect(world.term.buffer.active.viewportY).toBeLessThan(
      world.term.buffer.active.baseY,
    );

    await vi.waitFor(() => expect(washed(cover)).toBe(false));
    expect(cover.textContent).toContain("has control.");

    const term = world.term;
    act(() => term.scrollToBottom());
    await vi.waitFor(() => expect(washed(cover)).toBe(true));
  });

  /**
   * Seen on a simulator: the phone shows part of the desktop's taller screen,
   * so a drag back first moves the pane, not the terminal's history. Lifted
   * there, rows above the live ones were in view and the whole cover came
   * back over them.
   */
  it("stays a bar when the drag moved only the pane over a taller screen", async () => {
    world.term = await terminalWith(200);
    const term = world.term;
    // The renderer's measure, which an unopened xterm has not taken.
    (
      term as unknown as { _core: Record<string, unknown> }
    )._core._renderService = {
      dimensions: { css: { cell: { width: 8, height: ROW } } },
    };
    const scroller = await mirrored();
    // Half the grid's height: the pane scrolls over the screen it shows.
    Object.defineProperty(scroller, "clientWidth", { value: 320 });
    Object.defineProperty(scroller, "clientHeight", { value: 5 * ROW });
    const cover = await heldElsewhere();
    // Pinned to the prompt on the grid's last row.
    fireEvent.scroll(scroller);
    await vi.waitFor(() => expect(scroller.scrollTop).toBe(5 * ROW));
    const bottom = term.buffer.active.viewportY;

    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 150, 1000);
    slow(cover, "touchMove", 100 + 3 * ROW, 2000);
    slow(cover, "touchEnd", null, 2000);

    expect(scroller.scrollTop, "the pane moved").toBe(2 * ROW);
    expect(term.buffer.active.viewportY, "the history did not").toBe(bottom);
    // Long enough for every frame a lift starts to have run.
    await new Promise((r) => setTimeout(r, 100));
    expect(washed(cover)).toBe(false);
    expect(cover.getAttribute("data-reading")).toBe("true");
  });

  it("takes control from a tap on the bar while the view is back", async () => {
    world.term = await terminalWith(200);
    await mirrored();
    const cover = await heldElsewhere();
    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 150, 1000);
    slow(cover, "touchMove", 100 + 5 * ROW, 2000);
    slow(cover, "touchEnd", null, 2000);
    const bar = await screen.findByTestId("terminal-cover-bar");
    const afterDrag = takes().length;

    // A tap: down and up in place, then the click the browser makes of it.
    const lifted = [
      slow(bar, "touchStart", 300, 3000),
      slow(bar, "touchEnd", null, 3100),
    ];
    fireEvent.click(bar);

    await vi.waitFor(() =>
      expect(takes()).toEqual([["terminal_take", { id: PTY }]]),
    );
    expect([afterDrag, lifted]).toEqual([0, [true, true]]);
    expect(world.term.buffer.active.viewportY).toBeLessThan(
      world.term.buffer.active.baseY,
    );
  });

  /**
   * The cover is a live region, and words put back into one are said again. A
   * drag starting or ending changes how the cover is drawn, never what it says,
   * so a screen reader hears nothing; another device taking control is news.
   */
  it("says nothing again when a drag starts or ends, and speaks on a real change", async () => {
    world.term = await terminalWith(5);
    await mirrored();
    const cover = await heldElsewhere();
    const said: string[] = [];
    const watch = new MutationObserver((records) => {
      for (const r of records) {
        for (const n of r.addedNodes) said.push(`added ${n.textContent}`);
        for (const n of r.removedNodes) said.push(`removed ${n.textContent}`);
        if (r.type === "characterData")
          said.push(`text ${r.target.textContent}`);
      }
    });
    watch.observe(cover, {
      childList: true,
      characterData: true,
      subtree: true,
    });

    slow(cover, "touchStart", 100, 0);
    slow(cover, "touchMove", 160, 1000);
    await vi.waitFor(() => expect(washed(cover)).toBe(false));
    slow(cover, "touchEnd", null, 1000);
    await vi.waitFor(() => expect(washed(cover)).toBe(true));
    const overTheDrag = [...said];

    act(() => {
      emit({
        payload: {
          pty: PTY,
          holder: null,
          holdMs: 400,
          owner: { device: "iPad", connection: 4 },
        },
      });
    });
    await vi.waitFor(() => expect(cover.textContent).toContain("iPad"));
    await vi.waitFor(() => expect(said.length).toBeGreaterThan(0));
    watch.disconnect();

    expect(overTheDrag).toEqual([]);
  });

  it("does the same for the Not live cover of a mirrored terminal", async () => {
    world.term = await terminalWith(200);
    await mirrored(streamAway());
    const cover = await screen.findByTestId(
      "mirror-not-live",
      {},
      { timeout: 3000 },
    );
    expect(washed(cover), "the cover at the bottom").toBe(true);

    const term = world.term;
    act(() => term.scrollLines(-5));

    await vi.waitFor(() => expect(washed(cover)).toBe(false));
    expect(cover.textContent).toContain("Not live.");
    expect(cover.textContent).toContain("This is the last screen from");
    expect(
      screen
        .getByRole("button", { name: "Reconnect" })
        .getAttribute("data-size"),
    ).toBe("touch");

    act(() => term.scrollToBottom());
    await vi.waitFor(() => expect(washed(cover)).toBe(true));
  });

  it("does the same for the Not live cover of the phone's own terminal", async () => {
    world.phone = true;
    world.term = await terminalWith(200);
    const { TerminalPane } = await import("./TerminalPane");
    render(<TerminalPane leafId={2} visible />);
    act(() => setLinkStatus("lost"));
    const cover = await screen.findByTestId(
      "mirror-not-live",
      {},
      { timeout: 3000 },
    );
    expect(washed(cover), "the cover at the bottom").toBe(true);

    const term = world.term;
    act(() => term.scrollLines(-5));

    await vi.waitFor(() => expect(washed(cover)).toBe(false));
    expect(cover.textContent).toContain("Not live.");

    act(() => term.scrollToBottom());
    await vi.waitFor(() => expect(washed(cover)).toBe(true));
  });
});
