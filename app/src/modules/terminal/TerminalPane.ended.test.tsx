// @vitest-environment jsdom

import { act, cleanup, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, vi } from "vitest";
import {
  DesktopIpc,
  dropOrphanedStyleSheets,
  type IpcAnswer,
  installTerminalHost,
  it,
  renderPane,
} from "./terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("./terminalBoundary.test-support"));

/** Who the desktop says has each terminal now; none until a test says. */
let owner: unknown = null;
// The desktop's own answers: a new shell is pty 41.
const desktop: IpcAnswer = (cmd) => {
  if (cmd === "pty_open") return 41;
  if (cmd === "terminal_owner") return owner;
  return null;
};
const ipc = new DesktopIpc().install();
ipc.reset(desktop);
installTerminalHost();

const pool = await import("./lib/rendererPool");
const session = await import("./lib/useTerminalSession");
const { TERMINAL_OWNER_EVENT } = await import("./lib/terminalOwner");
// Loaded with the file, not inside the first test's time: the pane's module
// tree is most of what a first `renderPane` waited on.
await Promise.all([import("./TerminalPane"), import("@/modules/theme")]);

/** The desktop saying a phone has terminal `pty`. */
function phoneHolds(pty: number) {
  owner = {
    pty,
    holder: null,
    holdMs: 400,
    owner: { device: "Evan's iPhone", connection: 3 },
  };
  act(() => {
    ipc.emit(TERMINAL_OWNER_EVENT, owner);
  });
}
const ownerMark = (pane: HTMLElement) =>
  pane.querySelector('[data-testid="terminal-owner-blur"]');
const ownsSize = (leafId: number) =>
  session.terminalDebugStats().sessions.find((s) => s.leafId === leafId)
    ?.ownsSize;

let nextLeaf = 7000;

afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  ipc.reset(desktop);
  dropOrphanedStyleSheets();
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

/** Whether anything around the leaf's grid takes it out of focus and reach. */
function gridInert(leafId: number): boolean {
  const host = pool.getSlotForLeaf(leafId)?.host;
  if (!host) throw new Error(`leaf ${leafId} has no grid`);
  return host.closest("[inert]") !== null;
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

  // A gone shell has no control for anyone to hold: the pane neither says a
  // phone has it nor keeps following that phone's size.
  it("drops who has control when its service stops under it", async () => {
    const leafId = nextLeaf++;
    const { container } = await renderPane({ leafId });
    await waitFor(() => expect(session.ptyIdForLeaf(leafId)).toBe(41));
    const pane = container.firstElementChild as HTMLElement;
    phoneHolds(41);
    await waitFor(() => expect(ownerMark(pane)).not.toBeNull());
    expect(ownsSize(leafId)).toBe(false);

    act(() =>
      session.markPtyLost(
        41,
        "The terminal service stopped, so this shell has ended.",
        true,
      ),
    );
    await waitFor(() => expect(screen.getByTestId("shell-ended")).toBeTruthy());
    expect(ownerMark(pane)).toBeNull();
    expect(ownsSize(leafId)).toBe(true);
    // A late word about the gone shell takes nothing back.
    phoneHolds(41);
    expect(ownsSize(leafId)).toBe(true);
  });

  // A covered pane's own input sat under the cover, focusable and unseen, and
  // the terminal keeps Tab: a keyboard never reached the cover's button.
  it.each([
    ["ended", { kind: "ended", why: "stopped" }, "Start a new shell"],
    [
      "unread",
      { kind: "unread", error: "no answer", running: true },
      "Try again",
    ],
  ] as const)("takes its grid out of reach while covered (%s), and gives it back with a shell", async (_kind, notice, action) => {
    const leafId = nextLeaf++;
    session.claimEndedShell(leafId, notice);
    await renderPane({ leafId });
    await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
    expect(screen.getByRole("button", { name: action })).toBeTruthy();
    expect(gridInert(leafId)).toBe(true);

    await act(() => session.respawnSession(leafId));
    expect(screen.queryByTestId("shell-ended")).toBeNull();
    expect(gridInert(leafId)).toBe(false);
    // And the new shell takes typing from it.
    pool.getSlotForLeaf(leafId)?.term.input("x", true);
    await waitFor(() => expect(ipc.commands()).toContain("pty_write"));
  });

  // Control: a pane with its shell is seen.
  it("leaves a pane with a shell seen", async () => {
    const leafId = nextLeaf++;
    await renderPane({ leafId });
    await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
    expect(gridUnseen(leafId)).toBe(false);
  });
});
