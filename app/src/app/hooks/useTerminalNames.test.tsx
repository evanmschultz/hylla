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
          folder: "/Users/me/hylla",
          startedMs: 0,
          outputMs: 0,
          ended: null,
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

import { useTerminalNameSync } from "./useTerminalNames";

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
