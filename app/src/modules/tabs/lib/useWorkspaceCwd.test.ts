// @vitest-environment jsdom

import { renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { Tab, TerminalTab } from "./useTabs";
import {
  type ShellFolders,
  terminalTabCwd,
  useWorkspaceCwd,
} from "./useWorkspaceCwd";

const HOME = "/Users/me";
const PROJECT = "/Users/me/code/hylla/main";

/** A phone's tab mirroring desktop terminal `session`: it carries no folder. */
const mirrored = (id: number, session: number): TerminalTab => ({
  id,
  spaceId: "s",
  kind: "terminal",
  title: "zsh",
  paneTree: { kind: "leaf", id },
  activeLeafId: id,
  remote: { sessionId: session } as TerminalTab["remote"],
});

const board: Tab = { id: 9, spaceId: "s", kind: "kanban", title: "Board" };

/** The terminal service's word on each mirrored session's folder. */
const service = (
  folders: Record<number, string>,
  latest: string | null = null,
): ShellFolders => ({
  folderOf: (t) =>
    t.cwd ??
    (t.remote === undefined ? null : (folders[t.remote.sessionId] ?? null)),
  latest,
});

// F7: a tab given a running shell, after a relaunch or from a phone, hears no
// folder report until its shell's next prompt; the footer names the folder
// the terminal service reports for that shell, never "no directory".
describe("the folder a terminal tab's footer names", () => {
  const restored: TerminalTab = {
    id: 5,
    spaceId: "s",
    kind: "terminal",
    title: "zsh",
    paneTree: { kind: "leaf", id: 50, pty: 4 },
    activeLeafId: 50,
  };
  const reported: ShellFolders = {
    folderOf: (t) => (t.id === 5 ? PROJECT : null),
    latest: null,
  };

  it("is the service's report for a shell that has not said its folder yet", () => {
    expect(terminalTabCwd(restored, reported)).toBe(PROJECT);
  });

  it("is the pane's own report once the shell gives one", () => {
    const told: TerminalTab = {
      ...restored,
      paneTree: { kind: "leaf", id: 50, pty: 4, cwd: HOME },
    };
    expect(terminalTabCwd(told, reported)).toBe(HOME);
  });
});

describe("the folder the person works in, on a phone mirroring the desktop", () => {
  it("is the mirrored terminal's own folder, never the desktop's home", () => {
    const term = mirrored(1, 4);
    const { result } = renderHook(() =>
      useWorkspaceCwd(term, [term, board], HOME, service({ 4: PROJECT })),
    );
    expect(result.current.explorerRoot).toBe(PROJECT);
  });

  it("stays the terminal last worked in while the board is open", () => {
    const term = mirrored(1, 4);
    const { result, rerender } = renderHook(
      ({ active }: { active: Tab }) =>
        useWorkspaceCwd(active, [term, board], HOME, service({ 4: PROJECT })),
      { initialProps: { active: term as Tab } },
    );
    rerender({ active: board });
    expect(result.current.explorerRoot).toBe(PROJECT);
  });

  it("is the desktop terminal last busy when the phone shows none of its own", () => {
    const { result } = renderHook(() =>
      useWorkspaceCwd(board, [board], HOME, service({}, PROJECT)),
    );
    expect(result.current.explorerRoot).toBe(PROJECT);
  });

  it("passes over a phone tab whose folder is unknown for the desktop terminal last busy", () => {
    const unbound = mirrored(1, 7);
    const { result } = renderHook(() =>
      useWorkspaceCwd(board, [unbound, board], HOME, service({}, PROJECT)),
    );
    expect(result.current.explorerRoot).toBe(PROJECT);
  });

  it("never keeps the folder a phone tab was opened with, even once it was the tab shown", () => {
    // A phone tab opened at the desktop's launch folder, never bound to a
    // shell: the service knows nothing of it, and its own folder is stale.
    const stale: TerminalTab = { ...mirrored(1, 7), cwd: HOME };
    const phone: ShellFolders = { folderOf: () => null, latest: PROJECT };
    const { result, rerender } = renderHook(
      ({ active }: { active: Tab }) =>
        useWorkspaceCwd(active, [stale, board], HOME, phone),
      { initialProps: { active: stale as Tab } },
    );
    rerender({ active: board });
    expect(result.current.explorerRoot).toBe(PROJECT);
  });

  it("falls back to home only when no terminal anywhere names a folder", () => {
    const { result } = renderHook(() =>
      useWorkspaceCwd(board, [board], HOME, service({})),
    );
    expect(result.current.explorerRoot).toBe(HOME);
  });

  it("follows the shell as it moves, without the tab saying so", () => {
    const term = mirrored(1, 4);
    const { result, rerender } = renderHook(
      ({ folders }: { folders: ShellFolders }) =>
        useWorkspaceCwd(board, [term, board], HOME, folders),
      { initialProps: { folders: service({ 4: HOME }) } },
    );
    rerender({ folders: service({ 4: PROJECT }) });
    expect(result.current.explorerRoot).toBe(PROJECT);
  });
});

describe("on the desktop", () => {
  it("is the active terminal's own reported folder", () => {
    const term: TerminalTab = { ...mirrored(1, 4), remote: undefined };
    term.cwd = PROJECT;
    const { result } = renderHook(() =>
      useWorkspaceCwd(term, [term], HOME, service({}, "/elsewhere")),
    );
    expect(result.current.explorerRoot).toBe(PROJECT);
  });
});
