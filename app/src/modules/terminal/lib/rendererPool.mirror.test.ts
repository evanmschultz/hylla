// @vitest-environment jsdom

import { cleanup } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  bufferText,
  DesktopIpc,
  DesktopMirror,
  DesktopShells,
  installTerminalHost,
  mountSession,
  parsed,
} from "../terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

// Before the session module loads: it subscribes to the desktop as it does.
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering());

installTerminalHost();
const session = await import("./useTerminalSession");
const { POOL_MAX_SIZE, getSlotForLeaf } = await import("./rendererPool");

beforeEach(() => ipc.reset(shells.answering()));
afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
});

let nextLeaf = 1;

/**
 * A full-screen program's tab put out of sight, its grid then taken by the
 * tabs opened after it, and brought back. `print` is the program printing,
 * on whatever carries its output; the screen it had is "SCREEN-AT-9AM", and
 * what it printed while the tab had no grid is "OUTPUT-SINCE-9AM". Returns
 * what the terminal shows once it is back.
 */
async function comeBack(
  tab: Awaited<ReturnType<typeof mountSession>>,
  leafId: number,
  print: (text: string) => void,
): Promise<string> {
  print("\x1b[?1049hSCREEN-AT-9AM");
  await parsed(tab.term);
  // Out of sight, a full-screen program keeps its grid until one is wanted.
  tab.show(false);
  const others = [];
  for (let i = 0; i < POOL_MAX_SIZE; i++) {
    others.push(await mountSession(nextLeaf++));
  }
  expect(getSlotForLeaf(leafId)).toBeNull();
  print("OUTPUT-SINCE-9AM");
  // One of the newer tabs closes, so a grid is free again.
  others[0]?.close();
  tab.show(true);
  await vi.waitFor(() => expect(getSlotForLeaf(leafId)).not.toBeNull());
  await parsed(tab.term);
  return bufferText(tab.term);
}

describe("a full-screen program's tab coming back on screen", () => {
  it("a mirrored tab draws everything that arrived while it had no grid", async () => {
    // It cannot make the program redraw: the computer owns the terminal's
    // size. Dropping what arrived leaves the screen from when the grid was
    // taken, hours old, under a terminal that still takes typing.
    const desktop = new DesktopMirror(ipc, shells.answering());
    const connection = await desktop.connection();
    const leafId = nextLeaf++;
    const tab = await mountSession(leafId, {
      remote: { connection, sessionId: 3 },
    });
    await vi.waitFor(() => expect(connection.streaming).toBe(true));
    const shown = await comeBack(tab, leafId, (text) =>
      desktop.send({ kind: "output", data: new TextEncoder().encode(text) }),
    );
    expect(shown).toContain("SCREEN-AT-9AMOUTPUT-SINCE-9AM");
    // Nor was it asked to redraw: the desktop's session was never resized.
    expect(shells.sizes(3)).toEqual([]);
  });

  it("a tab that owns its size drops it and makes the program redraw", async () => {
    const leafId = nextLeaf++;
    const tab = await mountSession(leafId);
    const pty = tab.pty;
    const shown = await comeBack(tab, leafId, (text) =>
      shells.output(pty, text),
    );
    // Control: the screen it had is drawn, so the missing output is dropped.
    expect(shown).toContain("SCREEN-AT-9AM");
    expect(shown).not.toContain("OUTPUT-SINCE-9AM");
    // The redraw: one row taller and back, so the kernel signals the change.
    const { cols, rows } = tab.term;
    await vi.waitFor(() =>
      expect(shells.sizes(pty).slice(-2)).toEqual([
        [cols, rows + 1],
        [cols, rows],
      ]),
    );
  });
});
