// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import {
  refreshTerminalNames,
  useTerminalNames,
} from "@/modules/terminal/lib/terminalNames";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** The terminal service as the desktop answers it: one terminal, unnamed. */
const desktop = vi.hoisted(() => ({
  refusal: null as string | null,
  renames: [] as unknown[],
  folder: "/Users/me/hylla",
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    if (cmd === "pty_sessions") {
      return [
        {
          id: 3,
          shellPid: 503,
          name: null,
          command: "zsh",
          folder: desktop.folder,
          startedMs: 0,
          outputMs: 0,
          ended: null,
          service: "/data/sessions.sock",
        },
        // Ended since, though it printed last: no one works in it now.
        {
          id: 5,
          shellPid: 505,
          name: null,
          command: null,
          folder: "/Users/me/gone",
          startedMs: 0,
          outputMs: 10,
          ended: 0,
          service: "/data/sessions.sock",
        },
      ];
    }
    if (cmd === "pty_rename") {
      desktop.renames.push(args);
      if (desktop.refusal !== null) throw desktop.refusal;
      return null;
    }
    throw new Error(`unexpected ${cmd}`);
  }),
  transformCallback: vi.fn(() => 0),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));

const toast = vi.hoisted(() => Object.assign(vi.fn(), { error: vi.fn() }));
vi.mock("sonner", () => ({ toast }));

import type { ShellFolders } from "@/modules/tabs/lib/useWorkspaceCwd";
import { useShellFolders, useTerminalNameSync } from "./useTerminalNames";

/** A tab mirroring terminal 3, with a name it kept on its own. */
const tab = (customTitle: string): Tab =>
  ({
    id: 1,
    kind: "terminal",
    title: "api",
    paneTree: { kind: "leaf", id: 1 },
    activeLeafId: 1,
    customTitle,
    remote: { sessionId: 3 },
  }) as unknown as Tab;

function Sync(props: { tabs: Tab[]; updateTab: (id: number) => void }) {
  useTerminalNameSync(props.tabs, () => {}, props.updateTab);
  return null;
}

beforeEach(async () => {
  desktop.refusal = null;
  desktop.renames = [];
  desktop.folder = "/Users/me/hylla";
  // The names are one store for the page, read once it starts; each test
  // reads the service afresh.
  useTerminalNames.setState({
    sessions: [],
    names: new Map(),
    error: null,
    loaded: false,
  });
  await refreshTerminalNames();
});

afterEach(() => {
  cleanup();
  toast.error.mockClear();
});

describe("the folder a terminal tab's shell is in", () => {
  let seen: ShellFolders | null = null;
  function Folders({ shown = 1 }: { shown?: number }) {
    seen = useShellFolders(shown);
    return null;
  }

  it("is read again when the person moves to another tab, so a shell that moved is followed", async () => {
    const { rerender } = render(<Folders shown={1} />);
    await waitFor(() => expect(seen?.latest).toBe("/Users/me/hylla"));
    // The shell moved on the desktop; nothing told this screen.
    desktop.folder = "/Users/me/hylla/main";
    rerender(<Folders shown={2} />);
    await waitFor(() => expect(seen?.latest).toBe("/Users/me/hylla/main"));
  });

  it("is the service's report for a mirrored tab, which carries none", async () => {
    render(<Folders />);
    await waitFor(() => expect(seen?.latest).toBe("/Users/me/hylla"));
    const mirrored = tab("") as unknown as Parameters<
      ShellFolders["folderOf"]
    >[0];
    expect(seen?.folderOf(mirrored)).toBe("/Users/me/hylla");
  });

  it("is the service's report over the folder a phone's tab was opened in", async () => {
    render(<Folders />);
    await waitFor(() => expect(seen?.latest).toBe("/Users/me/hylla"));
    // A phone's tab keeps the folder it was opened in; its shell moved since.
    const opened = {
      ...(tab("") as object),
      cwd: "/Users/me/workspace",
    } as Parameters<ShellFolders["folderOf"]>[0];
    expect(seen?.folderOf(opened)).toBe("/Users/me/hylla");
  });

  it("is the tab's own report where the service has none", async () => {
    render(<Folders />);
    await waitFor(() => expect(seen?.latest).toBe("/Users/me/hylla"));
    const own = {
      ...(tab("") as object),
      cwd: "/Users/me/own",
      remote: { sessionId: 99 },
    } as Parameters<ShellFolders["folderOf"]>[0];
    expect(seen?.folderOf(own)).toBe("/Users/me/own");
  });

  it("on a phone, is nothing for a tab bound to no live terminal, never the folder it was opened with", async () => {
    const phone: { now: ShellFolders | null } = { now: null };
    function PhoneFolders() {
      phone.now = useShellFolders(1, false);
      return null;
    }
    render(<PhoneFolders />);
    await waitFor(() => expect(phone.now?.latest).toBe("/Users/me/hylla"));
    const unbound = {
      ...(tab("") as object),
      cwd: "/Users/me/workspace",
      remote: undefined,
    } as Parameters<ShellFolders["folderOf"]>[0];
    expect(phone.now?.folderOf(unbound)).toBeNull();
  });

  it("is nothing for a terminal whose shell has ended", async () => {
    render(<Folders />);
    await waitFor(() => expect(seen?.latest).toBe("/Users/me/hylla"));
    const ended = {
      ...(tab("") as object),
      remote: { sessionId: 5 },
    } as Parameters<ShellFolders["folderOf"]>[0];
    expect(seen?.folderOf(ended)).toBeNull();
  });
});

describe("a name a tab kept on its own", () => {
  it("is handed to the terminal service once, and the tab lets go of it", async () => {
    const updateTab = vi.fn();
    render(<Sync tabs={[tab("HYLLA - MAIN")]} updateTab={updateTab} />);
    await waitFor(() =>
      expect(updateTab).toHaveBeenCalledWith(1, { customTitle: "" }),
    );
    expect(desktop.renames).toEqual([{ id: 3, name: "HYLLA - MAIN" }]);
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("refused by the service says so out loud, and the tab keeps it", async () => {
    desktop.refusal =
      "a terminal's name may be at most 120 characters (`terminal.sessions` `name_max_chars` in settings.db); this one has 121";
    const updateTab = vi.fn();
    render(<Sync tabs={[tab("x".repeat(121))]} updateTab={updateTab} />);
    await waitFor(() => expect(toast.error).toHaveBeenCalledTimes(1));
    const [title, options] = toast.error.mock.calls[0] as [
      string,
      { description: string },
    ];
    expect(title).toBe("Could not keep this tab's name with its terminal");
    expect(options.description).toContain("at most 120 characters");
    expect(updateTab).not.toHaveBeenCalled();
  });
});
