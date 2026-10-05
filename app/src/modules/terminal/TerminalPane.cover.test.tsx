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
