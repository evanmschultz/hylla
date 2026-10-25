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

  /**
   * Past the frames a grid coming on screen waits before it takes focus, so
   * focus seen after this was put there by what the test did next.
   */
  const settled = async () => {
    for (let i = 0; i < 4; i++)
      await act(() => new Promise((r) => requestAnimationFrame(() => r(null))));
  };

  // The cover's button had the keyboard: once the cover goes with it, typing
  // goes on in the terminal, never on the page's body.
  it.each([
    ["ended", { kind: "ended", why: "stopped" }, "Start a new shell"],
    [
      "unread",
      { kind: "unread", error: "no answer", running: true },
      "Try again",
    ],
  ] as const)("gives the keyboard back to the terminal when its cover goes (%s)", async (_kind, notice, action) => {
    const leafId = nextLeaf++;
    session.claimEndedShell(leafId, notice);
    await renderPane({ leafId });
    await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
    await settled();
    const button = screen.getByRole("button", { name: action });
    button.focus();
    expect(document.activeElement).toBe(button);

    await act(() => session.respawnSession(leafId));
    expect(screen.queryByTestId("shell-ended")).toBeNull();
    await settled();
    const host = pool.getSlotForLeaf(leafId)?.host;
    expect(host?.contains(document.activeElement)).toBe(true);
  });

  // Control: a cover the keyboard never reached moves no focus as it goes,
  // the first time or any time after.
  it("leaves focus where it is when a cover the keyboard never reached goes", async () => {
    const leafId = nextLeaf++;
    session.claimEndedShell(leafId, { kind: "ended", why: "stopped" });
    await renderPane({ leafId });
    await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
    await settled();
    const coverAgain = async () => {
      act(() =>
        session.claimEndedShell(leafId, { kind: "ended", why: "stopped" }),
      );
      await waitFor(() =>
        expect(screen.getByTestId("shell-ended")).toBeTruthy(),
      );
      (document.activeElement as HTMLElement | null)?.blur();
    };
    const goes = async () => {
      await act(() => session.respawnSession(leafId));
      await settled();
    };
    const onTerminal = () =>
      !!pool.getSlotForLeaf(leafId)?.host.contains(document.activeElement);

    // jsdom lets the grid's mount-time focus into an inert subtree, which a
    // browser refuses: the keyboard starts on the page.
    (document.activeElement as HTMLElement | null)?.blur();
    await goes();
    expect(document.activeElement).toBe(document.body);
    // Control: the keyboard on its button comes back to the terminal.
    await coverAgain();
    screen.getByRole("button", { name: "Start a new shell" }).focus();
    await goes();
    expect(onTerminal()).toBe(true);
    // And a cover after that one, never reached, moves nothing either.
    await coverAgain();
    await goes();
    expect(document.activeElement).toBe(document.body);
  });

  // Tab from the cover's button to its detail is still the cover.
  it("gives the keyboard back after it moved around inside the cover", async () => {
    const leafId = nextLeaf++;
    session.claimEndedShell(leafId, {
      kind: "unread",
      error: "no answer",
      running: true,
    });
    await renderPane({ leafId });
    await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
    await settled();
    screen.getByRole("button", { name: "Try again" }).focus();
    const detail = screen.getByTestId("shell-ended").querySelector("summary");
    detail?.focus();
    expect(document.activeElement).toBe(detail);
    await settled();

    await act(() => session.respawnSession(leafId));
    await settled();
    const host = pool.getSlotForLeaf(leafId)?.host;
    expect(host?.contains(document.activeElement)).toBe(true);
  });

  // The keyboard left the cover with nowhere to go (a click on an empty part
  // of the window, another app), or the pane went out of sight: the cover
  // going later pulls no focus.
  it.each([
    [
      "the keyboard left it for nowhere",
      async () => {
        (document.activeElement as HTMLElement).blur();
      },
    ],
    [
      "its pane went out of sight",
      async (rerender: (visible: boolean) => Promise<void>) => {
        await rerender(false);
      },
    ],
  ] as const)("pulls no focus when the cover goes after %s", async (_why, leave) => {
    const leafId = nextLeaf++;
    session.claimEndedShell(leafId, { kind: "ended", why: "stopped" });
    const shown = await renderPane({ leafId });
    const [{ createElement }, { ThemeProvider }, { TerminalPane }] =
      await Promise.all([
        import("react"),
        import("@/modules/theme"),
        import("./TerminalPane"),
      ]);
    const rerender = async (visible: boolean) => {
      shown.rerender(
        createElement(
          ThemeProvider,
          null,
          createElement(TerminalPane, { leafId, visible }),
        ),
      );
      await settled();
    };
    await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
    await settled();
    screen.getByRole("button", { name: "Start a new shell" }).focus();
    await leave(rerender);

    await act(() => session.respawnSession(leafId));
    await settled();
    expect(document.activeElement).toBe(document.body);
  });

  // Control: focus the person put somewhere else stays there.
  it("leaves focus elsewhere where it is when its cover goes", async () => {
    const leafId = nextLeaf++;
    session.claimEndedShell(leafId, { kind: "ended", why: "stopped" });
    const { container } = await renderPane({ leafId });
    await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
    await settled();
    const elsewhere = document.createElement("button");
    container.appendChild(elsewhere);
    elsewhere.focus();

    await act(() => session.respawnSession(leafId));
    expect(screen.queryByTestId("shell-ended")).toBeNull();
    await settled();
    expect(document.activeElement).toBe(elsewhere);
  });

  // Control: a pane with its shell is seen.
  it("leaves a pane with a shell seen", async () => {
    const leafId = nextLeaf++;
    await renderPane({ leafId });
    await waitFor(() => expect(pool.getSlotForLeaf(leafId)).not.toBeNull());
    expect(gridUnseen(leafId)).toBe(false);
  });
});
