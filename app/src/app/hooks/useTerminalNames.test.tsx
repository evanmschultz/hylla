// @vitest-environment jsdom

import { setLinkStatus } from "@/lib/remote/linkStatus";
import { RemoteError } from "@/lib/remote/rpcClient";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import type { Tab } from "@/modules/tabs";
import {
  refreshTerminalNames,
  useTerminalNames,
} from "@/modules/terminal/lib/terminalNames";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** The terminal service as the desktop answers it: one terminal, unnamed. */
const desktop = vi.hoisted(() => ({
  refusal: null as unknown,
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
    if (cmd === "pty_reset_modes") {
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
import {
  resetTabTerminal,
  useRenameTerminalTab,
  useShellFolders,
  useTerminalNameSync,
} from "./useTerminalNames";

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

// F7: a desktop tab restored onto a running shell, or given one a phone
// started, is bound only when first shown. Until then it is still that
// terminal: it carries the service's name, the name the phone shows, and the
// folder the service reports, never a name of its own that changes later.
describe("a tab whose shell is not yet bound", () => {
  const restored = {
    id: 7,
    kind: "terminal",
    title: "Terminal 3",
    paneTree: { kind: "leaf", id: 70, pty: 3 },
    activeLeafId: 70,
  } as unknown as Tab;

  it("is named as the service names its terminal", async () => {
    const titles: (string | undefined)[] = [];
    function Named() {
      useTerminalNameSync(
        [restored],
        (titleOf) => titles.push(titleOf(restored as never)),
        () => {},
      );
      return null;
    }
    render(<Named />);
    await waitFor(() => expect(titles).toContain("hylla · zsh 3"));
  });

  it("is in the folder the service reports", async () => {
    const seen: { now: ShellFolders | null } = { now: null };
    function Folders() {
      seen.now = useShellFolders(1);
      return null;
    }
    render(<Folders />);
    await waitFor(() => expect(seen.now?.latest).toBe("/Users/me/hylla"));
    expect(seen.now?.folderOf(restored as never)).toBe("/Users/me/hylla");
  });
});

// DL-685 items 3-4: a split opens a second terminal in the tab, and moves the
// focus to it. The tab was the first terminal's, under that terminal's name,
// and a paired phone lists it so; a tab that took the new pane's name would
// give that one terminal two names, the old one on the phone.
describe("a tab split into two terminals", () => {
  const split = {
    id: 8,
    kind: "terminal",
    title: "Terminal 3",
    paneTree: {
      kind: "split",
      id: 80,
      dir: "row",
      children: [
        { kind: "leaf", id: 81, pty: 3 },
        { kind: "leaf", id: 82, pty: 5 },
      ],
    },
    // The split put the focus on the new pane.
    activeLeafId: 82,
  } as unknown as Tab;

  it("keeps the name of the terminal it was opened with", async () => {
    const titles: (string | undefined)[] = [];
    function Named() {
      useTerminalNameSync(
        [split],
        (titleOf) => titles.push(titleOf(split as never)),
        () => {},
      );
      return null;
    }
    render(<Named />);
    await waitFor(() => expect(titles).toContain("hylla · zsh 3"));
    expect(titles).not.toContain("gone 5");
  });

  it("renames the terminal it is named by, wherever the focus is", async () => {
    const tabs = { current: [split] };
    function Rename() {
      const rename = useRenameTerminalTab(tabs, vi.fn());
      return (
        <button type="button" onClick={() => rename(8, "api")}>
          rename
        </button>
      );
    }
    render(<Rename />);
    fireEvent.click(screen.getByRole("button"));
    await waitFor(() => expect(desktop.renames).toHaveLength(1));
    expect(desktop.renames).toEqual([{ id: 3, name: "api" }]);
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

  it("dropped by the phone's link says nothing, and is handed again once the link is back", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    desktop.refusal = new RemoteError(
      "disconnected",
      "link to the desktop failed: websocket failed: IO error: Broken pipe (os error 32)",
    );
    const updateTab = vi.fn();
    render(<Sync tabs={[tab("HYLLA - MAIN")]} updateTab={updateTab} />);
    await waitFor(() => expect(desktop.renames).toHaveLength(1));
    desktop.refusal = null;
    act(() => setLinkStatus("live"));
    await waitFor(() =>
      expect(updateTab).toHaveBeenCalledWith(1, { customTitle: "" }),
    );
    expect(desktop.renames).toHaveLength(2);
    expect(toast.error).not.toHaveBeenCalled();
    setLinkStatus("connecting");
    vi.restoreAllMocks();
  });
});

describe("a rename the person asks for", () => {
  it("over a link that is away says so in plain words, never the link's own error", async () => {
    desktop.refusal = new RemoteNotConnected("pty_rename");
    const updateTab = vi.fn();
    const tabs = { current: [tab("")] };
    function Rename() {
      const rename = useRenameTerminalTab(tabs, updateTab);
      return (
        <button type="button" onClick={() => rename(1, "api")}>
          rename
        </button>
      );
    }
    render(<Rename />);
    fireEvent.click(screen.getByRole("button"));
    await waitFor(() => expect(toast.error).toHaveBeenCalledTimes(1));
    const [title, options] = toast.error.mock.calls[0] as [
      string,
      { description: string },
    ];
    expect(title).toBe("Could not rename the terminal");
    expect(options.description).toBe(
      "Your computer is not connected. Try again once it is.",
    );
    expect(updateTab).not.toHaveBeenCalled();
  });
});

describe("a reset the person asks for", () => {
  it("refused by the desktop says so in plain words; its own words go to the log", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const raw =
      "pty-gone: pty_reset_modes: terminal 3 is gone; the desktop no longer has it";
    desktop.refusal = raw;
    resetTabTerminal(tab(""));
    await waitFor(() => expect(toast.error).toHaveBeenCalledTimes(1));
    const [title, options] = toast.error.mock.calls[0] as [
      string,
      { description: string },
    ];
    expect(title).toBe("Could not reset the terminal");
    expect(options.description).toBe(
      "The terminal service refused it. Its reason is in the log.",
    );
    expect(logged).toHaveBeenCalledWith("[hylla] resetting a terminal:", raw);
    vi.restoreAllMocks();
  });

  it("over a link that is away says so in plain words, never the link's own error", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    desktop.refusal = new RemoteNotConnected("pty_reset_modes");
    resetTabTerminal(tab(""));
    await waitFor(() => expect(toast.error).toHaveBeenCalledTimes(1));
    const [, options] = toast.error.mock.calls[0] as [
      string,
      { description: string },
    ];
    expect(options.description).toBe(
      "Your computer is not connected. Try again once it is.",
    );
    vi.restoreAllMocks();
  });
});
