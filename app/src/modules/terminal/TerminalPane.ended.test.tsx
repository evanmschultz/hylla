// @vitest-environment jsdom

import { act, cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  type IpcAnswer,
  installTerminalHost,
  renderPane,
} from "./terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("./terminalBoundary.test-support"));

// The desktop's own answers: a new shell is pty 41.
const desktop: IpcAnswer = (cmd) => (cmd === "pty_open" ? 41 : null);
const ipc = new DesktopIpc().install();
ipc.reset(desktop);
installTerminalHost();

const pool = await import("./lib/rendererPool");
const session = await import("./lib/useTerminalSession");

let nextLeaf = 7000;

afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  ipc.reset(desktop);
});

/** Whether anything around the leaf's grid keeps it from being seen. */
function gridUnseen(leafId: number): boolean {
  let el: HTMLElement | null = pool.getSlotForLeaf(leafId)?.host ?? null;
  if (el === null) throw new Error(`leaf ${leafId} has no grid`);
  for (; el !== null; el = el.parentElement) {
    if (el.style.opacity === "0") return true;
  }
  return false;
}

// Proof 4 (d24): the desktop's kept tab drew an empty cursor box at its top
// left, under the words saying its shell ended. No shell is there to show.
describe("a desktop pane whose shell ended with nobody closing it", () => {
  it("shows only the cover, no empty grid or cursor, until a new shell starts", async () => {
    const leafId = nextLeaf++;
    session.claimEndedShell(leafId, { kind: "ended", why: "stopped" });
    await renderPane({ leafId });
    await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
    expect(screen.getByTestId("shell-ended")).toBeTruthy();
    expect(gridUnseen(leafId)).toBe(true);
    expect(ipc.commands()).not.toContain("pty_open");

    await act(() => session.respawnSession(leafId));
    expect(screen.queryByTestId("shell-ended")).toBeNull();
    expect(gridUnseen(leafId)).toBe(false);
  });

  // Control: a pane with its shell is seen.
  it("leaves a pane with a shell seen", async () => {
    const leafId = nextLeaf++;
    await renderPane({ leafId });
    await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
    expect(gridUnseen(leafId)).toBe(false);
  });
});
