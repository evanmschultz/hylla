// @vitest-environment jsdom
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  installTerminalHost,
  slotAdapter,
  slotParams,
} from "../terminalBoundary.test-support";

// The pool reads the platform once, at import.
vi.hoisted(() => {
  Object.defineProperty(window.navigator, "userAgent", {
    configurable: true,
    value:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
  });
});

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

// The app's side across IPC: it kept nothing of these drops, so Tauri's paths
// are typed.
const answer = (cmd: string) => {
  if (cmd === "file_drop_kept") return null;
  throw new Error(`unexpected ${cmd}`);
};
const ipc = new DesktopIpc().install();
ipc.reset(answer);

installTerminalHost();
const { acquireSlot, configureRendererPool } = await import("./rendererPool");
const { useTerminalFileDrop } = await import("./useTerminalFileDrop");

/** Each leaf's typing since the last ask. */
const typed = new Map<number, string[]>();

beforeAll(() => {
  configureRendererPool(
    slotAdapter({
      resolveLeaf: (leafId) => ({
        writeToPty: (d: string) => typed.get(leafId)?.push(d),
        inputRefusal: () => null,
        resizePty() {},
        kickPty() {},
      }),
    }),
  );
});

afterEach(() => {
  cleanup();
  ipc.reset(answer);
  document.body.innerHTML = "";
  document.documentElement.style.removeProperty("--app-zoom");
  vi.unstubAllGlobals();
});

let nextLeaf = 100;
function bind(leafId: number) {
  typed.set(leafId, []);
  acquireSlot(slotParams(leafId));
}

/** Two terminals side by side, split at CSS x=`split`. */
function twoPanes(split: number) {
  const left = nextLeaf++;
  const right = nextLeaf++;
  bind(left);
  bind(right);
  document.body.innerHTML = `<div data-pane-leaf="${left}" id="left"></div><div data-pane-leaf="${right}" id="right"></div>`;
  const leftEl = document.getElementById("left") as HTMLElement;
  const rightEl = document.getElementById("right") as HTMLElement;
  const hits: [number, number][] = [];
  document.elementFromPoint = (x: number, y: number) => {
    hits.push([x, y]);
    return x < split ? leftEl : rightEl;
  };
  /** The leaves whose terminal was typed into since the last ask. */
  const typedInto = () =>
    [left, right].flatMap((leaf) => {
      const got = typed.get(leaf)?.length ? [leaf] : [];
      typed.set(leaf, []);
      return got;
    });
  return { left, right, hits, typedInto };
}

async function listening() {
  renderHook(() => useTerminalFileDrop());
  await new Promise((r) => setTimeout(r, 0));
  expect(ipc.listening("tauri://drag-drop")).toBe(1);
}

/** The desktop's drop at window point (x, y), as wry reports it. */
async function dropAt(x: number, y: number) {
  ipc.emit("tauri://drag-drop", { paths: ["/tmp/a.txt"], position: { x, y } });
  await new Promise((r) => setTimeout(r, 0));
}

// On macOS wry reports the drag point in window points, which the webview's
// page zoom never changes. The page lays out in CSS px, which ARE scaled by
// it. At 150% a window point is 1.5 CSS px, so hit-testing the raw point picks
// whatever sits 1.5x further from the corner: a different pane, or no pane.
describe("a native file drop under page zoom", () => {
  it("pastes into the pane under the cursor at 150% zoom", async () => {
    // A 800x600pt window at 150% is 533x400 CSS px, at a Retina dpr of 3.
    vi.stubGlobal("innerWidth", 533);
    vi.stubGlobal("innerHeight", 400);
    vi.stubGlobal("devicePixelRatio", 3);
    document.documentElement.style.setProperty("--app-zoom", "1.5");
    const panes = twoPanes(200);
    await listening();
    // The cursor is over the LEFT pane at CSS (150, 100): window point (225, 150).
    await dropAt(225, 150);
    expect(panes.hits[panes.hits.length - 1]).toEqual([150, 100]);
    expect(panes.typedInto()).toEqual([panes.left]);
  });

  // Each zoom puts the two panes' split at a different window point. A drop
  // just left of the split must land left, and just right of it right.
  it.each([
    [0.5, 1],
    [1, 2],
    [2, 4],
  ])("finds the right pane at %sx zoom (dpr %s)", async (zoom, dpr) => {
    vi.stubGlobal("innerWidth", Math.round(800 / zoom));
    vi.stubGlobal("innerHeight", Math.round(600 / zoom));
    vi.stubGlobal("devicePixelRatio", dpr);
    document.documentElement.style.setProperty("--app-zoom", String(zoom));
    const split = 200;
    const panes = twoPanes(split);
    await listening();
    await dropAt((split - 10) * zoom, 50 * zoom);
    expect(panes.typedInto()).toEqual([panes.left]);
    await dropAt((split + 10) * zoom, 50 * zoom);
    expect(panes.typedInto()).toEqual([panes.right]);
  });
});
