// @vitest-environment jsdom

import {
  endPairing,
  setLinkRemoved,
  setLinkStatus,
} from "@/lib/remote/linkStatus";
import { RemoteError } from "@/lib/remote/rpcClient";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import {
  forgetDesktopListing,
  heldDesktopListing,
  listDesktopSessions,
} from "@/modules/sidebar/lib/desktopSession";
import { forgetDesktopName } from "@/modules/terminal/lib/desktopName";
import { SESSIONS_EVENT } from "@/modules/terminal/lib/terminalNames";
import { rememberMyConnection } from "@/modules/terminal/lib/terminalOwner";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TerminalsList } from "./TerminalsList";

type Session = {
  id: number;
  cols: number;
  rows: number;
  shell_pid: number;
  kept?: { name: string; why: "restart" | "stopped" | "unread" };
};

/** What the computer answers each command with; an Error is a refusal. */
const computer = {
  sessions: [] as Session[] | Error,
  name: "Evans-MacBook-Pro" as string | Error,
  owners: new Map<number, unknown>(),
  /** What the terminal service says of each terminal, for its name. */
  described: [] as unknown[],
};

const invoke = vi.fn(async (cmd: string, args?: unknown): Promise<unknown> => {
  const answer = (v: unknown) => {
    if (v instanceof Error) throw v;
    return v;
  };
  if (cmd === "remote_sessions") return answer(computer.sessions);
  if (cmd === "desktop_name") return answer(computer.name);
  if (cmd === "pty_sessions") return computer.described;
  if (cmd === "terminal_owner") {
    return computer.owners.get((args as { id: number }).id) ?? null;
  }
  return null;
});
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invoke(cmd, args),
  transformCallback: () => 0,
}));
/** What this phone listens to on the computer, by event name. */
const heard = new Map<string, Set<() => void>>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, handler: () => void) => {
    const all = heard.get(event) ?? new Set();
    all.add(handler);
    heard.set(event, all);
    return () => all.delete(handler);
  },
}));
/** The computer telling every listener `event` happened. */
const tell = (event: string) => {
  for (const handler of heard.get(event) ?? []) handler();
};

beforeEach(() => {
  computer.sessions = [];
  computer.name = "Evans-MacBook-Pro";
  computer.owners.clear();
  computer.described = [];
  forgetDesktopName();
  forgetDesktopListing();
  // This phone, as the computer numbers its connection.
  rememberMyConnection(7);
});

afterEach(() => {
  cleanup();
  invoke.mockClear();
  setLinkStatus("connecting");
});

const session = (id: number, shell_pid: number): Session => ({
  id,
  cols: 80,
  rows: 24,
  shell_pid,
});

/** A phone tab showing the computer's terminal `sessionId`, run by `shellPid`. */
const showing = (
  id: number,
  sessionId: number,
  shellPid: number,
  name?: string,
) =>
  ({
    id,
    kind: "terminal",
    spaceId: "s",
    title: name ?? `Terminal ${sessionId}`,
    customTitle: name ?? `Terminal ${sessionId}`,
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
    remote: { connection: {}, sessionId, shellPid },
  }) as unknown as Tab;

/** A terminal this phone started; its shell is bound in `SHELLS`. */
const started = (id: number) =>
  ({
    id,
    kind: "terminal",
    spaceId: "s",
    title: "evan",
    cwd: "/Users/evan",
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
  }) as Tab;

/** Leaf to the shell it runs on the computer. */
const bound = new Map<number, number>();
const SHELLS = {
  of: (leaf: number) => bound.get(leaf) ?? null,
  subscribe: () => () => {},
};

const rows = () =>
  [...screen.getByTestId("terminal-rows").querySelectorAll("li button")].map(
    (b) => b.textContent ?? "",
  );
const last = (row: string[]) => row[row.length - 1];
/** A row's lines, as a reader meets them. */
const lines = (button: Element) =>
  [...button.querySelectorAll(":scope > span")].flatMap((line, i) =>
    i === 0
      ? [line.textContent ?? ""]
      : [...line.children].map((part) => part.textContent ?? ""),
  );
const allLines = () =>
  [...screen.getByTestId("terminal-rows").querySelectorAll("li button")].map(
    lines,
  );

const DESKTOP = { device: "iPhone", onAttach: vi.fn() };

describe("the phone's terminal list", () => {
  // F7: one name per terminal on both screens. A terminal the computer lists
  // that this phone has no name for yet is named as the terminal service
  // names it, the name the desktop's tab shows, never by its number.
  it("names a terminal the computer lists as the service names it", async () => {
    computer.sessions = [session(2, 200)];
    computer.described = [
      {
        id: 2,
        shellPid: 200,
        name: null,
        command: "zsh",
        folder: "/Users/evan/workspace",
        startedMs: null,
        outputMs: null,
        ended: null,
        service: "test",
      },
    ];
    render(
      <TerminalsList
        terminals={[]}
        activeId={0}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={DESKTOP}
        shells={SHELLS}
      />,
    );
    await waitFor(() =>
      expect(allLines()).toEqual([
        ["workspace · zsh 2", "on Evans-MacBook-Pro"],
      ]),
    );
  });

  it("is one list: no section for the phone and none for the computer", async () => {
    computer.sessions = [session(1, 100), session(2, 200), session(3, 300)];
    bound.set(10, 4);
    render(
      <TerminalsList
        terminals={[started(1), showing(2, 2, 200)]}
        activeId={2}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={DESKTOP}
        shells={SHELLS}
      />,
    );
    await waitFor(() => expect(allLines()).toHaveLength(4));

    // One heading, one list, and the two old section titles are gone.
    expect(screen.getAllByRole("heading").map((h) => h.textContent)).toEqual([
      "Terminals",
    ]);
    expect(screen.queryAllByRole("region")).toHaveLength(1);
    expect(screen.getAllByRole("list")).toHaveLength(1);
    expect(document.body.textContent).not.toMatch(/this phone/i);
    expect(document.body.textContent).not.toMatch(/your computer/i);
    expect(rows().length).toBe(4);
  });

  it("gives each running terminal one row, named by its number and its computer", async () => {
    computer.sessions = [session(1, 100), session(2, 200), session(3, 300)];
    bound.set(10, 4);
    setLinkStatus("live");
    render(
      <TerminalsList
        terminals={[started(1), showing(2, 2, 200)]}
        activeId={2}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={DESKTOP}
        shells={SHELLS}
      />,
    );
    const mac = { device: "this Mac", connection: 0 };
    computer.owners.set(3, { pty: 3, holder: null, holdMs: 400, owner: mac });
    await waitFor(() =>
      expect(allLines()).toEqual([
        ["Terminal 1", "on Evans-MacBook-Pro"],
        ["Terminal 2", "on Evans-MacBook-Pro", "On screen"],
        ["Terminal 3", "on Evans-MacBook-Pro", "Evans-MacBook-Pro has control"],
        // One this phone started: its tab is titled by its folder, so the
        // row carries the folder too.
        ["Terminal 4", "on Evans-MacBook-Pro", "in evan"],
      ]),
    );
    // The terminal a tab shows is listed once, never again as the computer's.
    expect(screen.getAllByText("Terminal 2")).toHaveLength(1);
    expect(
      screen
        .getByRole("button", { name: /^Terminal 2/ })
        .getAttribute("aria-current"),
    ).toBe("page");
    expect(
      screen
        .getByRole("button", { name: /^Terminal 1/ })
        .getAttribute("aria-current"),
    ).toBeNull();
  });

  // New tapped while the computer was closed left a tab whose shell never
  // started: it stayed a "New terminal … On screen" row with nothing behind
  // it, four rows for three terminals, through every relaunch.
  it("lists no row for a tab whose shell never started, and lists it once it has", async () => {
    computer.sessions = [session(1, 100), session(2, 200), session(3, 300)];
    setLinkStatus("live");
    const props = {
      terminals: [started(11), showing(2, 2, 200)],
      activeId: 11,
      onPick: vi.fn(),
      onNew: vi.fn(),
      desktop: DESKTOP,
      shells: SHELLS,
    };
    const { rerender } = render(<TerminalsList {...props} />);
    await waitFor(() => expect(allLines()).toHaveLength(3));
    await new Promise((r) => setTimeout(r, 20));
    expect(allLines().map((l) => l[0])).toEqual([
      "Terminal 1",
      "Terminal 2",
      "Terminal 3",
    ]);
    expect(screen.queryByTestId("on-screen")).toBeNull();
    // Control: once its shell has a number, the same tab is a row.
    bound.set(110, 4);
    try {
      computer.sessions = [...computer.sessions, session(4, 400)];
      rerender(<TerminalsList {...props} />);
      await waitFor(() =>
        expect(allLines().map((l) => l[0])).toContain("Terminal 4"),
      );
      expect(screen.getByTestId("on-screen")).toBeTruthy();
    } finally {
      bound.delete(110);
    }
  });

  it("a tap shows the terminal: its tab where one shows it, else it opens one", async () => {
    computer.sessions = [session(2, 200), session(3, 300)];
    const onPick = vi.fn();
    const onAttach = vi.fn();
    render(
      <TerminalsList
        terminals={[showing(5, 2, 200)]}
        activeId={0}
        onPick={onPick}
        onNew={vi.fn()}
        desktop={{ device: "iPhone", onAttach }}
        shells={SHELLS}
      />,
    );
    fireEvent.click(await screen.findByRole("button", { name: /^Terminal 3/ }));
    expect(onPick).not.toHaveBeenCalled();
    expect(onAttach.mock.calls[0][0]).toMatchObject({
      sessionId: 3,
      shellPid: 300,
    });

    fireEvent.click(screen.getByRole("button", { name: /^Terminal 2/ }));
    expect(onPick).toHaveBeenCalledWith(5);
    expect(onAttach).toHaveBeenCalledTimes(1);
  });

  it("says who is in a terminal: this reader, someone typing, or someone holding it", async () => {
    computer.sessions = [session(1, 100), session(2, 200), session(3, 300)];
    const me = { device: "iPhone", connection: 7 };
    const ipad = { device: "Evan's iPad", connection: 9 };
    computer.owners.set(1, { pty: 1, holder: null, holdMs: 400, owner: me });
    computer.owners.set(2, { pty: 2, holder: ipad, holdMs: 400, owner: ipad });
    computer.owners.set(3, { pty: 3, holder: null, holdMs: 400, owner: ipad });
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      render(
        <TerminalsList
          terminals={[]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      await waitFor(() =>
        expect(allLines().map(last)).toEqual([
          "Yours",
          "Evan's iPad is typing",
          "Evan's iPad has control",
        ]),
      );
      // A burst ends by running out, and the row stops saying "typing" then.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(401);
      });
      expect(allLines().map(last)).toEqual([
        "Yours",
        "Evan's iPad has control",
        "Evan's iPad has control",
      ]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps the reader's own name for a terminal, and drops a name a build gave it", async () => {
    computer.sessions = [session(2, 200), session(6, 600)];
    render(
      <TerminalsList
        terminals={[
          showing(1, 2, 200, "deploy"),
          showing(2, 6, 600, "desktop 6"),
        ]}
        activeId={0}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={DESKTOP}
        shells={SHELLS}
      />,
    );
    await waitFor(() =>
      expect(allLines().map((l) => l[0])).toEqual(["deploy", "Terminal 6"]),
    );
  });

  it("lists a reused number as the shell that has it now, never the tab's ended one", async () => {
    computer.sessions = [session(2, 999)];
    const onAttach = vi.fn();
    const onPick = vi.fn();
    const real = invoke.getMockImplementation();
    if (!real) throw new Error("the computer's answers are not set");
    let answer: (v: Session[]) => void = () => {};
    const listing = new Promise<Session[]>((resolve) => (answer = resolve));
    try {
      invoke.mockImplementation((cmd, args) =>
        cmd === "remote_sessions" ? listing : real(cmd, args),
      );
      render(
        <TerminalsList
          terminals={[showing(2, 2, 200)]}
          activeId={2}
          onPick={onPick}
          onNew={vi.fn()}
          desktop={{ device: "iPhone", onAttach }}
          shells={SHELLS}
        />,
      );
      // One row is also the old tab while the computer's answer is pending.
      expect(screen.getByText("Loading...")).toBeTruthy();
      expect(
        screen
          .getByRole("button", { name: /^Terminal 2/ })
          .getAttribute("aria-current"),
      ).toBe("page");
      await act(async () => {
        answer([session(2, 999)]);
        await listing;
      });
      await waitFor(() => {
        expect(screen.queryByText("Loading...")).toBeNull();
        expect(allLines().map((line) => line[0])).toEqual(["Terminal 2"]);
        expect(
          screen
            .getByRole("button", { name: /^Terminal 2/ })
            .getAttribute("aria-current"),
        ).toBeNull();
      });
      fireEvent.click(screen.getByRole("button", { name: /^Terminal 2/ }));
      expect(onAttach).toHaveBeenCalledTimes(1);
      expect(onAttach.mock.calls[0][0]).toMatchObject({
        sessionId: 2,
        shellPid: 999,
      });
      expect(onPick).not.toHaveBeenCalled();
    } finally {
      try {
        await act(async () => {
          answer([session(2, 999)]);
          await listing;
        });
      } finally {
        invoke.mockImplementation(real);
      }
    }
  });

  // The phone reads the computer's terminals all the time it is paired, to
  // keep its tabs. A list opened later shows that read at once, then the
  // answer to its own read, so it never opens empty while the link answers.
  it("opens on the terminals the phone last read, and takes its own read when it lands", async () => {
    computer.sessions = [session(51, 510), session(52, 520)];
    await listDesktopSessions();
    const real = invoke.getMockImplementation();
    if (!real) throw new Error("the computer's answers are not set");
    let answer: (v: Session[]) => void = () => {};
    const listing = new Promise<Session[]>((resolve) => (answer = resolve));
    try {
      invoke.mockImplementation((cmd, args) =>
        cmd === "remote_sessions" ? listing : real(cmd, args),
      );
      render(
        <TerminalsList
          terminals={[]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      // The first frame, before any answer: the rows already known.
      expect(allLines().map((line) => line[0])).toEqual([
        "Terminal 51",
        "Terminal 52",
      ]);
      expect(screen.queryByText("Loading...")).toBeNull();
      await act(async () => {
        answer([session(51, 510), session(53, 530)]);
        await listing;
      });
      await waitFor(() =>
        expect(allLines().map((line) => line[0])).toEqual([
          "Terminal 51",
          "Terminal 53",
        ]),
      );
    } finally {
      try {
        await act(async () => {
          answer([]);
          await listing;
        });
      } finally {
        invoke.mockImplementation(real);
      }
    }
  });

  // A terminal closed while the list was shut is gone from the phone's next
  // read, which the close itself sets off; the list opens on that read.
  it("never opens on a terminal closed since, nor on another computer's", async () => {
    computer.sessions = [session(51, 510), session(52, 520)];
    await listDesktopSessions();
    computer.sessions = [session(51, 510)];
    await listDesktopSessions();
    const real = invoke.getMockImplementation();
    if (!real) throw new Error("the computer's answers are not set");
    const never = new Promise<Session[]>(() => {});
    try {
      invoke.mockImplementation((cmd, args) =>
        cmd === "remote_sessions" ? never : real(cmd, args),
      );
      const list = (
        <TerminalsList
          terminals={[]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />
      );
      render(list);
      expect(allLines().map((line) => line[0])).toEqual(["Terminal 51"]);
      cleanup();
      // Paired with another computer: the old one's terminals are not its.
      endPairing();
      render(list);
      expect(screen.queryByTestId("terminal-rows")).toBeNull();
      expect(screen.getByText("Loading...")).toBeTruthy();
    } finally {
      invoke.mockImplementation(real);
    }
  });

  // A read still crossing the link when the pairing ends answers for the
  // computer that is gone: its terminals are never held for the next list.
  it("never holds a list that lands after the pairing ended, and holds the next pairing's", async () => {
    const real = invoke.getMockImplementation();
    if (!real) throw new Error("the computer's answers are not set");
    let answer: (v: Session[]) => void = () => {};
    const late = new Promise<Session[]>((resolve) => (answer = resolve));
    const never = new Promise<Session[]>(() => {});
    try {
      invoke.mockImplementation((cmd, args) =>
        cmd === "remote_sessions" ? late : real(cmd, args),
      );
      const read = listDesktopSessions();
      endPairing();
      answer([session(61, 610), session(62, 620)]);
      await read;
      expect(heldDesktopListing()).toBeNull();

      invoke.mockImplementation((cmd, args) =>
        cmd === "remote_sessions" ? never : real(cmd, args),
      );
      render(
        <TerminalsList
          terminals={[]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      expect(screen.queryByTestId("terminal-rows")).toBeNull();
      expect(screen.getByText("Loading...")).toBeTruthy();
      cleanup();

      // Control: the new pairing's first read is held as before.
      invoke.mockImplementation(real);
      computer.sessions = [session(63, 630)];
      await listDesktopSessions();
      expect(heldDesktopListing()).toEqual([session(63, 630)]);
    } finally {
      invoke.mockImplementation(real);
    }
  });

  // DL-660 item 2: a terminal closed from any device is on no list. The tab
  // that showed it is closed where it was open; until then it is no row.
  it("lists no row for a tab whose terminal the computer no longer lists", async () => {
    computer.sessions = [session(1, 100)];
    render(
      <TerminalsList
        terminals={[
          showing(2, 1, 100, "workspace · sleep"),
          showing(3, 3, 300),
        ]}
        activeId={2}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={DESKTOP}
        shells={SHELLS}
      />,
    );
    await waitFor(() =>
      expect(allLines().map((l) => l[0])).toEqual(["workspace · sleep"]),
    );
  });

  // DL-661: the terminal service restarted and nobody closed anything. The
  // desktop keeps each tab whose shell ended, so the phone lists the same
  // tabs, by the desktop's names, each marked that its shell ended. A tab the
  // phone shows stays its row; one it does not show is a row that opens it.
  it("lists the desktop's kept tabs as the desktop names them, marked ended", async () => {
    setLinkStatus("live");
    computer.sessions = [
      {
        id: 2,
        cols: 0,
        rows: 0,
        shell_pid: 0,
        kept: { name: "workspace", why: "stopped" },
      },
      {
        id: 5,
        cols: 0,
        rows: 0,
        shell_pid: 0,
        kept: { name: "notes", why: "restart" },
      },
    ];
    render(
      <TerminalsList
        terminals={[showing(2, 2, 200)]}
        activeId={2}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={DESKTOP}
        shells={SHELLS}
      />,
    );
    await waitFor(() =>
      expect(allLines()).toEqual([
        ["workspace", "on Evans-MacBook-Pro", "On screen", "Shell ended"],
        ["notes", "on Evans-MacBook-Pro", "Shell ended"],
      ]),
    );
    expect(screen.queryByText(/No terminals yet/)).toBeNull();
  });

  // The pane it shows says "Not live" while the link is away: a row that
  // still said "On screen" then claimed a live terminal the phone could not
  // show. It says what the pane says, and "On screen" once the link is live.
  it("never says a terminal is on screen while the link is not live", async () => {
    computer.sessions = [session(2, 200)];
    for (const status of ["lost", "connecting"] as const) {
      setLinkStatus(status);
      try {
        render(
          <TerminalsList
            terminals={[showing(2, 2, 200)]}
            activeId={2}
            onPick={vi.fn()}
            onNew={vi.fn()}
            desktop={DESKTOP}
            shells={SHELLS}
          />,
        );
        await waitFor(() => expect(allLines()).toHaveLength(1));
        expect({ status, row: allLines()[0] }).toEqual({
          status,
          row: ["Terminal 2", "on Evans-MacBook-Pro", "Not live"],
        });
        expect(screen.queryByTestId("on-screen")).toBeNull();
        // Still the one this phone shows, for a screen reader too.
        expect(
          screen
            .getByRole("button", { name: /^Terminal 2/ })
            .getAttribute("aria-current"),
        ).toBe("page");
        act(() => setLinkStatus("live"));
        expect(allLines()[0]).toEqual([
          "Terminal 2",
          "on Evans-MacBook-Pro",
          "On screen",
        ]);
      } finally {
        setLinkStatus("connecting");
        cleanup();
      }
    }
  });

  it("names no computer it was not told, and still lists what the phone shows", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    computer.name = new Error("desktop_name: not in the declared commands");
    computer.sessions = new Error(
      "pty_sessions: daemon: IO error: Broken pipe (os error 32)",
    );
    render(
      <TerminalsList
        terminals={[showing(2, 2, 200)]}
        activeId={2}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={DESKTOP}
        shells={SHELLS}
      />,
    );
    const alert = await screen.findByRole("alert");
    // Plain words for the person; the desktop's own error chain is logged.
    expect(alert.textContent).toBe(
      "Could not list the terminals on your computer. Try Refresh.",
    );
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(logged).toHaveBeenCalledWith(
      "[hylla] terminals could not be listed:",
      "Error: pty_sessions: daemon: IO error: Broken pipe (os error 32)",
    );
    logged.mockRestore();
    expect(allLines()[0].slice(0, 2)).toEqual([
      "Terminal 2",
      "on your computer",
    ]);

    // Refresh asks again, and the answer replaces the error.
    computer.sessions = [session(2, 200), session(3, 300)];
    const refresh = screen.getByRole("button", { name: "Refresh" });
    // 44 pt at any zoom: `min-h-11` is 44 CSS px, under 44 pt on a zoomed-out phone.
    expect(refresh.className.split(/\s+/)).toContain("min-h-(--touch-target)");
    fireEvent.click(refresh);
    await waitFor(() => expect(allLines()).toHaveLength(2));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  // DL-578 item 2: a dropped link is said once, by the phone's band, with
  // its way back. A listing that failed because of it says nothing more.
  it("says nothing of a failed listing while the link is down, and says it once the link is back", async () => {
    computer.sessions = new Error("link away");
    setLinkStatus("lost");
    try {
      render(
        <TerminalsList
          terminals={[showing(2, 2, 200)]}
          activeId={2}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      await waitFor(() => expect(screen.queryByText(/Loading/)).toBeNull());
      expect(screen.queryByRole("alert")).toBeNull();
      // Its rows stay: the phone still shows what it shows.
      expect(allLines()[0][0]).toBe("Terminal 2");
      act(() => setLinkStatus("live"));
      expect(await screen.findByRole("alert")).toBeTruthy();
    } finally {
      setLinkStatus("connecting");
    }
  });

  // The answer crosses the link from another program: one that is not a list
  // of terminals is the computer's fault, said plainly, and the terminals this
  // phone already shows stay usable.
  it("an answer that is not a list of terminals is a plain error, and the tabs shown stay", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    for (const bad of [
      null,
      { sessions: [] },
      "terminals",
      [{ id: "1", cols: 80, rows: 24, shell_pid: 100 }],
      [session(1, 100), null],
    ]) {
      computer.sessions = bad as Session[];
      render(
        <TerminalsList
          terminals={[showing(1, 2, 200, "build")]}
          activeId={1}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      const said = await screen.findByRole("alert");
      expect(said.textContent).toBe(
        "Could not list the terminals on Evans-MacBook-Pro. Try Refresh.",
      );
      expect(allLines()[0][0]).toBe("build");
      cleanup();
    }
    expect(logged).toHaveBeenCalledWith(
      "[hylla] terminals could not be listed:",
      expect.stringContaining("remote_sessions answered"),
    );
    vi.restoreAllMocks();
  });

  // iOS kills the socket while the app is in the background: the listing on
  // coming back fails on the dead link, or before the new one is up, while
  // the banner already says the phone is reconnecting.
  it("a listing the link failed under is no error: one plain line, and the list once the link is back", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    for (const away of [
      new RemoteError(
        "disconnected",
        "link to the desktop failed: websocket failed: IO error: Broken pipe (os error 32)",
      ),
      new RemoteNotConnected("remote_sessions"),
    ]) {
      computer.sessions = away;
      setLinkStatus("connecting");
      // Each round is a phone that has read no list yet.
      forgetDesktopListing();
      render(
        <TerminalsList
          terminals={[]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      // The computer by its own name, never "your computer" (DL-686 item 3).
      const said = await screen.findByText(
        "The terminals show once Evans-MacBook-Pro connects.",
      );
      expect(said.getAttribute("role")).toBe("status");
      expect(screen.queryByRole("alert")).toBeNull();
      expect(document.body.textContent).not.toMatch(
        /os error|Broken pipe|websocket|hylla_|remote_sessions/,
      );
      // Not "no terminals": the phone has not been told yet.
      expect(screen.queryByText(/No terminals yet/)).toBeNull();

      computer.sessions = [session(1, 100)];
      act(() => setLinkStatus("live"));
      await waitFor(() => expect(allLines()).toHaveLength(1));
      expect(screen.queryByText(/The terminals show once/)).toBeNull();
      cleanup();
    }
    setLinkStatus("connecting");
    vi.restoreAllMocks();
  });

  // A computer that never said its name is "your computer", mid-sentence.
  it("a listing that waits on a computer with no name says your computer, in lower case", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    computer.name = new Error("desktop_name: not in the declared commands");
    computer.sessions = new RemoteNotConnected("remote_sessions");
    setLinkStatus("connecting");
    try {
      render(
        <TerminalsList
          terminals={[]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      await screen.findByText(
        "The terminals show once your computer connects.",
      );
    } finally {
      setLinkStatus("connecting");
      vi.restoreAllMocks();
    }
  });

  // A line saying the terminals will show reads as false under terminals that
  // already show.
  it("a listing that waits on the link says nothing under terminals that are listed", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    computer.sessions = new RemoteNotConnected("remote_sessions");
    setLinkStatus("connecting");
    try {
      render(
        <TerminalsList
          terminals={[showing(2, 2, 200)]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      await waitFor(() => expect(screen.queryByText(/Loading/)).toBeNull());
      expect(allLines()).toHaveLength(1);
      expect(screen.queryByText(/The terminals show once/)).toBeNull();
    } finally {
      setLinkStatus("connecting");
      vi.restoreAllMocks();
    }
  });

  // The computer removed this phone: no listing is coming and none will. The
  // band says why, once; the list says only its effect, never that the
  // computer will connect, and offers no Refresh that cannot work.
  it("removed, the list says only that terminals are off, with no Refresh", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    computer.sessions = new RemoteNotConnected("remote_sessions");
    setLinkStatus("lost");
    setLinkRemoved(true);
    try {
      render(
        <TerminalsList
          terminals={[showing(2, 2, 200)]}
          activeId={2}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      const off = await screen.findByTestId("terminals-off");
      await new Promise((r) => setTimeout(r, 20));
      expect({
        said: off.textContent,
        connects: /connects|connect/i.test(document.body.textContent ?? ""),
        cause: /removed|pair again/i.test(document.body.textContent ?? ""),
        refresh: screen.queryByRole("button", { name: /^refresh$/i }),
        // Nothing can start a terminal, so nothing offers to.
        start: screen.queryByRole("button", { name: /new/i }),
        alert: screen.queryByRole("alert"),
      }).toEqual({
        said: "Terminals are off.",
        connects: false,
        cause: false,
        refresh: null,
        start: null,
        alert: null,
      });
      // The same list, the mark lifted: New is back.
      act(() => setLinkRemoved(false));
      expect(
        screen.getByRole("button", { name: "New terminal" }).textContent,
      ).toBe("New");
    } finally {
      setLinkRemoved(false);
      setLinkStatus("connecting");
      vi.restoreAllMocks();
    }
  });

  // Removed, a row is only the last screen the phone kept of a terminal. A
  // tab whose shell never started kept no screen of one, so it is no row.
  it("removed, names each row as the last screen of its terminal, never as New", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    computer.sessions = new RemoteNotConnected("remote_sessions");
    setLinkStatus("lost");
    try {
      render(
        <TerminalsList
          terminals={[started(9), showing(2, 2, 200)]}
          activeId={2}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      await waitFor(() => expect(allLines()).toHaveLength(1));
      const before = allLines().map((l) => l[0]);
      act(() => setLinkRemoved(true));
      expect({
        before,
        after: allLines().map((l) => l[0]),
        anyNew: screen.queryAllByRole("button", { name: /new/i }).length,
      }).toEqual({
        before: ["Terminal 2"],
        after: ["Last screen of Terminal 2"],
        anyNew: 0,
      });
    } finally {
      setLinkRemoved(false);
      setLinkStatus("connecting");
      vi.restoreAllMocks();
    }
  });

  // The computer says nothing when a terminal opens or closes there. A list
  // left open showed last minute's terminals until Refresh was tapped.
  it("an open list finds a terminal opened on the computer, and loses one closed there", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      computer.sessions = [session(1, 100)];
      render(
        <TerminalsList
          terminals={[]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      await waitFor(() => expect(allLines()).toHaveLength(1));

      computer.sessions = [session(2, 200), session(3, 300)];
      await act(async () => {
        await vi.advanceTimersByTimeAsync(3000);
      });
      await waitFor(() =>
        expect(allLines().map((l) => l[0])).toEqual([
          "Terminal 2",
          "Terminal 3",
        ]),
      );
    } finally {
      vi.useRealTimers();
    }
  });

  // The computer tells every phone when a terminal opens or closes there, so
  // a list left open shows it at once, never a poll later (DL-656).
  it("an open list shows a terminal opened on the computer the moment it is told", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: false });
    try {
      computer.sessions = [session(1, 100)];
      render(
        <TerminalsList
          terminals={[]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(allLines()).toHaveLength(1);

      computer.sessions = [session(1, 100), session(2, 200)];
      await act(async () => {
        tell(SESSIONS_EVENT);
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(allLines().map((l) => l[0])).toEqual(["Terminal 1", "Terminal 2"]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("a telling that lands while the list is being read is read once more", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: false });
    const real = invoke.getMockImplementation();
    if (!real) throw new Error("the computer's answers are not set");
    try {
      // The first listing is held until the test answers it.
      let answer: (v: Session[]) => void = () => {};
      let held = false;
      invoke.mockImplementation((cmd, args) => {
        if (cmd !== "remote_sessions" || held) return real(cmd, args);
        held = true;
        return new Promise<unknown>((r) => (answer = r));
      });
      render(
        <TerminalsList
          terminals={[]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      computer.sessions = [session(1, 100)];
      await act(async () => {
        tell(SESSIONS_EVENT);
        // The first read answers with the list from before the terminal opened.
        answer([]);
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(allLines().map((l) => l[0])).toEqual(["Terminal 1"]);
    } finally {
      invoke.mockImplementation(real);
      vi.useRealTimers();
    }
  });

  // The name follows the program running in the terminal. The phone read the
  // name once and kept "zsh" while the desktop's tab said "sleep".
  it("an open list renames a terminal when the program in it changes", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const described = (command: string) => [
      {
        id: 5,
        shellPid: 500,
        name: null,
        command,
        folder: "/Users/evan/workspace",
        startedMs: null,
        outputMs: null,
        ended: null,
        service: "test",
      },
    ];
    try {
      computer.sessions = [session(5, 500)];
      computer.described = described("zsh");
      render(
        <TerminalsList
          terminals={[]}
          activeId={0}
          onPick={vi.fn()}
          onNew={vi.fn()}
          desktop={DESKTOP}
          shells={SHELLS}
        />,
      );
      await waitFor(() => expect(allLines()[0]?.[0]).toBe("workspace · zsh 5"));

      computer.described = described("sleep");
      await act(async () => {
        await vi.advanceTimersByTimeAsync(3000);
      });
      await waitFor(() =>
        expect(allLines()[0]?.[0]).toBe("workspace · sleep 5"),
      );
    } finally {
      vi.useRealTimers();
    }
  });

  it("says so when there is none, and New starts one on the computer", async () => {
    const onNew = vi.fn();
    render(
      <TerminalsList
        terminals={[]}
        activeId={0}
        onPick={() => {}}
        onNew={onNew}
        desktop={DESKTOP}
        shells={SHELLS}
      />,
    );
    expect(
      await screen.findByText(
        "No terminals yet. New starts one on Evans-MacBook-Pro.",
      ),
    ).toBeTruthy();
    const button = screen.getByRole("button", { name: "New terminal" });
    // The word on screen is inside the name a screen reader says.
    expect(button.textContent).toBe("New");
    fireEvent.click(button);
    expect(onNew).toHaveBeenCalledTimes(1);
  });
});
