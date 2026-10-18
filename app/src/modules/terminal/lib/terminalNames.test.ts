// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";

/** What the terminal service answers `pty_sessions` with, per test. */
const service = vi.hoisted(() => ({ answer: [] as unknown }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    if (cmd === "pty_sessions") {
      if (service.answer instanceof Error) throw service.answer;
      return service.answer;
    }
    throw new Error(`unexpected ${cmd}`);
  }),
}));
/** The page's event handlers by event name, so a test can raise one. */
const heard = vi.hoisted(() => new Map<string, Array<() => void>>());
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (event: string, handler: () => void) => {
    heard.set(event, [...(heard.get(event) ?? []), handler]);
    return () => {};
  }),
}));

import { linkInfos, linkNotices } from "@/lib/remote/linkStatus";
import { RemoteError } from "@/lib/remote/rpcClient";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { closedWords, sayTabGone } from "./closedHere";
import {
  describedName,
  folderName,
  listedComputer,
  refreshTerminalNames,
  SESSIONS_EVENT,
  startTerminalNames,
  type TerminalSession,
  terminalNames,
  useTerminalNames,
} from "./terminalNames";

function session(
  id: number,
  over: Partial<TerminalSession> = {},
): TerminalSession {
  return {
    id,
    shellPid: 1000 + id,
    name: null,
    command: "zsh",
    folder: "/Users/me/code/hylla",
    startedMs: 1,
    outputMs: 2,
    ended: null,
    service: "/data/sessions.sock",
    computer: "3f1c9a52-7d10-4c1e-9a7b-0d5e2f6a8b41",
    ...over,
  };
}

describe("terminal names (DL-462)", () => {
  it("names a terminal by its folder and running command", () => {
    const names = terminalNames([
      session(1),
      session(2, { command: "claude" }),
      session(3, { folder: "/Users/me/notes", command: "vim" }),
    ]);
    expect([...names]).toEqual([
      [1, "hylla · zsh 1"],
      [2, "hylla · claude 2"],
      [3, "notes · vim 3"],
    ]);
  });

  // DL-685 item 3: a terminal's number is its own, given once at open and
  // the same on every screen, so a close elsewhere never moves it.
  it("a terminal keeps its number when another one closes", () => {
    const before = terminalNames([
      session(4, { command: "claude" }),
      session(9, { command: "claude" }),
      session(12, { command: "claude" }),
      session(5),
    ]);
    const after = terminalNames([
      session(9, { command: "claude" }),
      session(12, { command: "claude" }),
    ]);
    expect([after.get(9), after.get(12)]).toEqual([
      before.get(9),
      before.get(12),
    ]);
    expect([before.get(9), before.get(5)]).toEqual([
      "hylla · claude 9",
      "hylla · zsh 5",
    ]);
  });

  it("shows a given name as it is, and it takes no number", () => {
    const names = terminalNames([
      session(1, { name: "HYLLA - MAIN", command: "claude" }),
      session(2, { name: "HYLLA - SIG", command: "claude" }),
      session(3, { command: "claude" }),
    ]);
    expect(names.get(1)).toBe("HYLLA - MAIN");
    expect(names.get(2)).toBe("HYLLA - SIG");
    expect(names.get(3)).toBe("hylla · claude 3");
  });

  it("says what it can when the service knows only part, and the number when it knows nothing", () => {
    const names = terminalNames([
      session(1, { folder: null }),
      session(2, { command: null }),
      session(3, { folder: null, command: null }),
      session(4, { folder: null, command: null, ended: 0 }),
    ]);
    expect([...names.values()]).toEqual([
      "zsh 1",
      "hylla 2",
      "Terminal 3",
      "Ended terminal 4",
    ]);
  });

  it("reads a folder's last part, and the root as itself", () => {
    expect(folderName("/Users/me/code/hylla/")).toBe("hylla");
    expect(folderName("C:\\Users\\me")).toBe("me");
    expect(folderName("/")).toBe("/");
    expect(describedName(session(1, { folder: "/" }))).toBe("/ · zsh");
  });
});

describe("reading the terminals from the service", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    useTerminalNames.setState({
      sessions: [],
      names: new Map(),
      error: null,
      loaded: false,
    });
  });

  it("an empty list is no terminals, and no error", async () => {
    service.answer = [];
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    await refreshTerminalNames();
    const state = useTerminalNames.getState();
    expect(state).toMatchObject({ sessions: [], error: null, loaded: true });
    expect(logged).not.toHaveBeenCalled();
  });

  it("a listing the phone's link failed under is no error: the names shown stay", async () => {
    service.answer = [session(1)];
    await refreshTerminalNames();
    const logged = vi.spyOn(console, "warn").mockImplementation(() => {});
    for (const away of [
      new RemoteNotConnected("pty_sessions"),
      new RemoteError(
        "disconnected",
        "link to the desktop failed: websocket failed: IO error: Broken pipe (os error 32)",
      ),
    ]) {
      service.answer = away;
      await refreshTerminalNames();
    }
    const state = useTerminalNames.getState();
    expect(state.error).toBeNull();
    expect([...state.names]).toEqual([[1, "hylla · zsh 1"]]);
    expect(logged).toHaveBeenCalledTimes(2);
  });

  it("an answer that is not a list is the service's fault, said in those words", async () => {
    service.answer = null;
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    await refreshTerminalNames();
    const { error, loaded } = useTerminalNames.getState();
    expect(loaded).toBe(true);
    expect(error).toBe(
      "Error: pty_sessions answered null, not a list of terminals",
    );
    expect(logged).toHaveBeenCalledWith(
      "[hylla] could not list the terminals:",
      error,
    );
  });

  // A close is matched by computer and number; the computer is the one whose
  // list was read last. A list with no terminal is the same computer's.
  it("knows which computer listed its terminals last, through an empty list", async () => {
    service.answer = [session(1, { computer: "computer-a" })];
    await refreshTerminalNames();
    const first = listedComputer();
    service.answer = [];
    await refreshTerminalNames();
    const empty = listedComputer();
    service.answer = [session(1, { computer: "computer-b" })];
    await refreshTerminalNames();
    expect([first, empty, listedComputer()]).toEqual([
      "computer-a",
      "computer-a",
      "computer-b",
    ]);
  });

  it("a terminal running another program is renamed when the service says so, shown or not", async () => {
    service.answer = [session(1)];
    startTerminalNames();
    await vi.waitFor(() =>
      expect([...useTerminalNames.getState().names]).toEqual([
        [1, "hylla · zsh 1"],
      ]),
    );
    service.answer = [session(1, { command: "sleep" })];
    expect(heard.get(SESSIONS_EVENT)?.length ?? 0).toBeGreaterThan(0);
    for (const handler of heard.get(SESSIONS_EVENT) ?? []) handler();
    await vi.waitFor(() =>
      expect([...useTerminalNames.getState().names]).toEqual([
        [1, "hylla · sleep 1"],
      ]),
    );
  });

  // DL-685 item 2: a close the computer reports, an `exit` included, is said
  // on the phone as a close, in plain words, never as a terminal lost.
  it("a terminal the computer says was closed goes from a phone tab as a close", async () => {
    const MAC = "computer-mac";
    service.answer = [session(4, { computer: MAC })];
    startTerminalNames();
    await refreshTerminalNames();
    const handlers = (heard.get(SESSIONS_EVENT) ?? []) as unknown as Array<
      (e: { payload: unknown }) => void
    >;
    expect(handlers.length).toBeGreaterThan(0);
    for (const handler of handlers)
      handler({ payload: { id: 4, closed: true } });
    sayTabGone("gone:1", "hylla · zsh 4", 4, MAC, 1);
    expect([linkInfos(), linkNotices()]).toEqual([
      [closedWords("hylla · zsh 4")],
      [],
    ]);
  });
});
