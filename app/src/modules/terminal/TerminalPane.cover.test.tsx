// @vitest-environment jsdom

import { fireEvent } from "@testing-library/dom";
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
  isPhoneBuild: () => false,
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

async function mirrored() {
  const { TerminalPane } = await import("./TerminalPane");
  const remote = {
    sessionId: PTY,
    connection: { state: "attached", on: () => () => {} },
  } as unknown as RemoteTarget;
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
});
