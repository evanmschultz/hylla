// @vitest-environment jsdom
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

type DropPayload = {
  type: "enter" | "over" | "drop" | "leave";
  paths?: string[];
  position?: { x: number; y: number };
};

const drag = vi.hoisted(() => ({
  handler: null as ((e: { payload: DropPayload }) => void) | null,
}));
const pasted = vi.hoisted(() => ({ calls: [] as [number, string][] }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent(cb: (e: { payload: DropPayload }) => void) {
      drag.handler = cb;
      return Promise.resolve(() => {});
    },
  }),
}));
vi.mock("./rendererPool", () => ({
  pasteIntoLeaf: (leaf: number, text: string) => {
    pasted.calls.push([leaf, text]);
    return { reached: true };
  },
}));
vi.mock("./useTerminalSession", () => ({ leafLocalCwd: () => null }));
// The app kept nothing of these drops: Tauri's paths are typed.
vi.mock("@tauri-apps/api/core", () => ({ invoke: async () => null }));

const settle = () => new Promise((r) => setTimeout(r, 0));

afterEach(() => {
  cleanup();
  drag.handler = null;
  pasted.calls = [];
  document.body.innerHTML = "";
  document.documentElement.style.removeProperty("--app-zoom");
  vi.unstubAllGlobals();
});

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

    // Two panes side by side, split at CSS x=200.
    document.body.innerHTML =
      '<div data-pane-leaf="1" id="left"></div><div data-pane-leaf="2" id="right"></div>';
    const left = document.getElementById("left") as HTMLElement;
    const right = document.getElementById("right") as HTMLElement;
    const hits: [number, number][] = [];
    document.elementFromPoint = (x: number, y: number) => {
      hits.push([x, y]);
      return x < 200 ? left : right;
    };

    const { useTerminalFileDrop } = await import("./useTerminalFileDrop");
    renderHook(() => useTerminalFileDrop());
    await Promise.resolve();
    expect(drag.handler).not.toBeNull();

    // The cursor is over the LEFT pane at CSS (150, 100): window point (225, 150).
    drag.handler?.({
      payload: {
        type: "drop",
        paths: ["/tmp/a.txt"],
        position: { x: 225, y: 150 },
      },
    });
    await settle();

    expect(hits[hits.length - 1]).toEqual([150, 100]);
    expect(pasted.calls.map(([leaf]) => leaf)).toEqual([1]);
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

    document.body.innerHTML =
      '<div data-pane-leaf="1" id="left"></div><div data-pane-leaf="2" id="right"></div>';
    const left = document.getElementById("left") as HTMLElement;
    const right = document.getElementById("right") as HTMLElement;
    const split = 200;
    document.elementFromPoint = (x: number) => (x < split ? left : right);

    const { useTerminalFileDrop } = await import("./useTerminalFileDrop");
    renderHook(() => useTerminalFileDrop());
    await Promise.resolve();

    for (const [cssX, leaf] of [
      [split - 10, 1],
      [split + 10, 2],
    ] as const) {
      drag.handler?.({
        payload: {
          type: "drop",
          paths: ["/tmp/a.txt"],
          position: { x: cssX * zoom, y: 50 * zoom },
        },
      });
      await settle();
      expect(pasted.calls.pop()?.[0]).toBe(leaf);
    }
  });
});
