// @vitest-environment jsdom

import { setLinkRemoved, setLinkStatus } from "@/lib/remote/linkStatus";
import { RemoteError } from "@/lib/remote/rpcClient";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { forgetDesktopName } from "@/modules/terminal/lib/desktopName";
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

type Session = { id: number; cols: number; rows: number; shell_pid: number };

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
vi.mock("@tauri-apps/api/event", () => ({
  listen: async () => () => {},
}));

beforeEach(() => {
  computer.sessions = [];
  computer.name = "Evans-MacBook-Pro";
  computer.owners.clear();
  computer.described = [];
  forgetDesktopName();
  // This phone, as the computer numbers its connection.
  rememberMyConnection(7);
});

afterEach(() => {
  cleanup();
  invoke.mockClear();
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
      expect(allLines()).toEqual([["workspace · zsh", "on Evans-MacBook-Pro"]]),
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

  it("lists a reused number as a second terminal when its shell is another", async () => {
    computer.sessions = [session(2, 999)];
    const onAttach = vi.fn();
    render(
      <TerminalsList
        terminals={[showing(2, 2, 200)]}
        activeId={2}
        onPick={vi.fn()}
        onNew={vi.fn()}
        desktop={{ device: "iPhone", onAttach }}
        shells={SHELLS}
      />,
    );
    await waitFor(() => expect(allLines()).toHaveLength(2));
    const both = screen.getAllByRole("button", { name: /^Terminal 2/ });
    fireEvent.click(both[1]);
    expect(onAttach.mock.calls[0][0]).toMatchObject({
      sessionId: 2,
      shellPid: 999,
    });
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
      "Could not list the terminals on the paired computer. Try Refresh.",
    );
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(logged).toHaveBeenCalledWith(
      "[hylla] terminals could not be listed:",
      "Error: pty_sessions: daemon: IO error: Broken pipe (os error 32)",
    );
    logged.mockRestore();
    expect(allLines()[0].slice(0, 2)).toEqual([
      "Terminal 2",
      "on the paired computer",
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
      const said = await screen.findByText(
        "The terminals show once your computer connects.",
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
      expect(
        screen.queryByText("The terminals show once your computer connects."),
      ).toBeNull();
      cleanup();
    }
    setLinkStatus("connecting");
    vi.restoreAllMocks();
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
  // tab whose shell never started read "New terminal", which looks like the
  // action that starts one.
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
      // Control: on a phone still paired, the unstarted one is "New terminal".
      await waitFor(() => expect(allLines()).toHaveLength(2));
      const before = allLines().map((l) => l[0]);
      act(() => setLinkRemoved(true));
      expect({
        before,
        after: allLines().map((l) => l[0]),
        anyNew: screen.queryAllByRole("button", { name: /new/i }).length,
      }).toEqual({
        before: ["Terminal 2", "New terminal"],
        after: ["Last screen of Terminal 2", "Last screen of a terminal"],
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
