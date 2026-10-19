// @vitest-environment jsdom

import { cleanup, fireEvent, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  type IpcAnswer,
  installTerminalHost,
  renderPane,
} from "./terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("./terminalBoundary.test-support"));

const PTY = 51;

// The desktop's own answers: a new shell is pty 51, nobody holds it yet, and
// a phone is on the link.
const desktop: IpcAnswer = (cmd) => {
  switch (cmd) {
    case "pty_open":
      return PTY;
    case "terminal_owner":
      return null;
    case "remote_connections":
      return [{ connection: 3, deviceId: "d", label: "iPhone" }];
    default:
      return null;
  }
};
const ipc = new DesktopIpc().install();
ipc.reset(desktop);
installTerminalHost();

const pool = await import("./lib/rendererPool");
const session = await import("./lib/useTerminalSession");
// The pane's module graph is transformed here, once, rather than inside
// whichever test happens to render first.
await Promise.all([import("./TerminalPane"), import("@/modules/theme")]);

let nextLeaf = 9100;

afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  ipc.reset(desktop);
});

/**
 * DL-685 item 1: a desktop click inside a phone's opener hold is refused in
 * words, even before the cover is up. Only the pane can hear that click, so
 * each kind of desktop pane hands the cursor its surface; without it the click
 * goes straight to the shell and the hold is never asked about.
 */
describe("a click on a desktop pane while a phone is on the link", () => {
  for (const blocks of [false, true]) {
    it(`asks the computer for control (${blocks ? "blocks" : "plain"} pane)`, async () => {
      const leafId = nextLeaf++;
      await renderPane({ leafId, blocks });
      await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(PTY));
      await waitFor(() =>
        expect(ipc.commands()).toContain("remote_connections"),
      );
      const grid = pool.getSlotForLeaf(leafId)?.host as HTMLElement;

      // The phone's list lands after mount: ask until the pane listens.
      await waitFor(() => {
        fireEvent.pointerDown(grid);
        expect(ipc.argsOf("terminal_take")).toContainEqual({ id: PTY });
      });
    });
  }
});
