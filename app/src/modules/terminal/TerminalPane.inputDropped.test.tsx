// @vitest-environment jsdom

import { act, cleanup, screen, waitFor } from "@testing-library/react";
import type { Terminal } from "@xterm/xterm";
import { afterEach, describe, expect, vi } from "vitest";
import {
  bufferText,
  DesktopIpc,
  dropOrphanedStyleSheets,
  type IpcAnswer,
  installTerminalHost,
  it,
  parsed,
  renderPane,
} from "./terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("./terminalBoundary.test-support"));

// The desktop's own answers: every new shell is pty 41.
const desktop: IpcAnswer = (cmd) => (cmd === "pty_open" ? 41 : null);
const ipc = new DesktopIpc().install();
ipc.reset(desktop);
installTerminalHost();

const pool = await import("./lib/rendererPool");
const session = await import("./lib/useTerminalSession");
await Promise.all([import("./TerminalPane"), import("@/modules/theme")]);

afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  ipc.reset(desktop);
  dropOrphanedStyleSheets();
});

/** How many times the pane said its typing was dropped. */
async function saidDropped(leafId: number): Promise<number> {
  const term = pool.getSlotForLeaf(leafId)?.term as Terminal;
  await parsed(term);
  return (
    bufferText(term).split("[hylla] The program in this terminal").length - 1
  );
}

// The page's first panes: the word that typing was dropped is heard from the
// first terminal on, once however many panes there are.
describe("desktop panes whose program did not read the typing", () => {
  it("say it once, in the pane whose shell it was, and keep the shell", async () => {
    await renderPane({ leafId: 9100 });
    await waitFor(() => expect(session.ptyIdForLeaf(9100)).toBe(41));
    await renderPane({ leafId: 9101 });
    await waitFor(() => expect(session.ptyIdForLeaf(9101)).toBe(41));
    expect(ipc.listening(session.PTY_INPUT_DROPPED_EVENT)).toBe(1);

    act(() => {
      ipc.emit(session.PTY_INPUT_DROPPED_EVENT, {
        id: 41,
        undelivered: 12,
        waited_ms: 10000,
      });
    });
    const shown = session.leafIdForPty(41) as number;
    await waitFor(async () => expect(await saidDropped(shown)).toBe(1));
    expect(screen.queryByTestId("shell-ended")).toBeNull();
  });
});
