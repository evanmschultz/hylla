// @vitest-environment jsdom
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  installTerminalHost,
  mountSession,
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
// are typed. Before the session module loads: it subscribes as it does.
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
const answer = shells.answering((cmd) => {
  if (cmd === "file_drop_kept") return null;
  throw new Error(`unexpected ${cmd}`);
});
ipc.reset(answer);

installTerminalHost();
const session = await import("./useTerminalSession");
const { useTerminalFileDrop } = await import("./useTerminalFileDrop");

afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  ipc.reset(answer);
  document.body.innerHTML = "";
  document.documentElement.style.removeProperty("--app-zoom");
  vi.unstubAllGlobals();
});

let nextLeaf = 100;

/** A pane on the page holding a terminal tab, its shell open. */
async function paneWithTerminal(leafId: number) {
  const pane = document.createElement("div");
  pane.dataset.paneLeaf = String(leafId);
  document.body.appendChild(pane);
  const tab = await mountSession(leafId, { container: pane });
  return { pane, pty: tab.pty };
}

/** Two terminals side by side, split at CSS x=`split`. */
async function twoPanes(split: number) {
  const left = nextLeaf++;
  const right = nextLeaf++;
  const l = await paneWithTerminal(left);
  const r = await paneWithTerminal(right);
  const hits: [number, number][] = [];
  document.elementFromPoint = (x: number, y: number) => {
    hits.push([x, y]);
    return x < split ? l.pane : r.pane;
  };
  const seen = new Map([
    [left, 0],
    [right, 0],
  ]);
  /** The leaves whose shell was typed into since the last ask. */
  const typedInto = () =>
    [
      [left, l.pty],
      [right, r.pty],
    ].flatMap(([leaf, pty]) => {
      const now = shells.typed(pty).length;
      const got = now > (seen.get(leaf) ?? 0) ? [leaf] : [];
      seen.set(leaf, now);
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
    const panes = await twoPanes(200);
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
    const panes = await twoPanes(split);
    await listening();
    await dropAt((split - 10) * zoom, 50 * zoom);
    expect(panes.typedInto()).toEqual([panes.left]);
    await dropAt((split + 10) * zoom, 50 * zoom);
    expect(panes.typedInto()).toEqual([panes.right]);
  });
});
