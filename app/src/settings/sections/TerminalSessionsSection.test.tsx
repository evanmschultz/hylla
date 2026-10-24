// @vitest-environment jsdom

import { takeClosedHere } from "@/modules/terminal/lib/closedHere";
import {
  refreshTerminalNames,
  type TerminalSession,
  useTerminalNames,
} from "@/modules/terminal/lib/terminalNames";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import {
  runsLine,
  span,
  TerminalSessionsSection,
  timesLine,
} from "./TerminalSessionsSection";

/** The desktop's terminal service, as `pty_sessions` and friends answer. */
let held: TerminalSession[];
let calls: { cmd: string; args: unknown }[];
let refuse: string | null;

/** The computer's own id, as its terminal list carries it. */
const COMPUTER = "3f1c9a52-7d10-4c1e-9a7b-0d5e2f6a8b41";

function terminal(id: number, over: Partial<TerminalSession> = {}) {
  return {
    id,
    shellPid: 500 + id,
    name: null,
    command: "zsh",
    folder: "/Users/me/hylla",
    startedMs: Date.now() - 2 * 3600_000,
    outputMs: Date.now() - 5 * 60_000,
    ended: null,
    service: "/data/sessions.sock",
    computer: COMPUTER,
    ...over,
  } satisfies TerminalSession;
}

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

beforeEach(() => {
  // The names are one store for the page; each test starts from none read.
  useTerminalNames.setState({
    sessions: [],
    names: new Map(),
    error: null,
    loaded: false,
  });
  held = [terminal(3), terminal(7, { command: "claude" })];
  calls = [];
  refuse = null;
  mockIPC(
    (cmd, args) => {
      calls.push({ cmd, args });
      if (refuse !== null && cmd !== "pty_sessions") throw refuse;
      if (cmd === "pty_sessions") return held;
      if (cmd === "pty_end") {
        const { id } = args as { id: number };
        held = held.filter((t) => t.id !== id);
        return null;
      }
      if (cmd === "pty_rename") {
        const { id, name } = args as { id: number; name: string | null };
        held = held.map((t) => (t.id === id ? { ...t, name } : t));
        return null;
      }
      if (cmd === "pty_reset_modes") return null;
      return null;
    },
    { shouldMockEvents: true },
  );
});

afterEach(() => {
  cleanup();
  clearMocks();
});

const rows = () => screen.findAllByTestId("terminal-session-row");

describe("Settings › Terminal sessions", () => {
  it("lists each running terminal by name, with what runs in it and for how long", async () => {
    render(<TerminalSessionsSection />);
    const [first, second] = await rows();
    expect(within(first).getByText("hylla · zsh 3")).toBeTruthy();
    expect(within(first).getByText("zsh in hylla")).toBeTruthy();
    expect(
      within(first).getByText(/started 2h 0m ago · quiet for 5m/),
    ).toBeTruthy();
    expect(within(second).getByText("hylla · claude 7")).toBeTruthy();
  });

  it("closes a terminal only after the person confirms, and it leaves the list", async () => {
    render(<TerminalSessionsSection />);
    await rows();
    fireEvent.click(
      screen.getByRole("button", { name: "Close hylla · claude 7" }),
    );
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText(/everything running in it/)).toBeTruthy();
    expect(calls.some((c) => c.cmd === "pty_end")).toBe(false);
    fireEvent.click(within(dialog).getByRole("button", { name: "Keep it" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(calls.some((c) => c.cmd === "pty_end")).toBe(false);

    fireEvent.click(
      screen.getByRole("button", { name: "Close hylla · claude 7" }),
    );
    fireEvent.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", {
        name: "Close terminal",
      }),
    );
    await waitFor(() =>
      expect(screen.getAllByTestId("terminal-session-row")).toHaveLength(1),
    );
    expect(calls.filter((c) => c.cmd === "pty_end")).toEqual([
      { cmd: "pty_end", args: { id: 7 } },
    ]);
  });

  it("keeps a name the person gives, and an empty one goes back to folder and program", async () => {
    render(<TerminalSessionsSection />);
    await rows();
    fireEvent.click(
      screen.getByRole("button", { name: "Rename hylla · zsh 3" }),
    );
    const box = screen.getByRole("textbox", {
      name: "New name for hylla · zsh 3",
    });
    fireEvent.change(box, { target: { value: "  HYLLA - MAIN " } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("HYLLA - MAIN")).toBeTruthy();
    expect(calls.find((c) => c.cmd === "pty_rename")?.args).toEqual({
      id: 3,
      name: "HYLLA - MAIN",
    });

    fireEvent.click(
      screen.getByRole("button", { name: "Rename HYLLA - MAIN" }),
    );
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "  " } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("hylla · zsh 3")).toBeTruthy();
    const renames = calls.filter((c) => c.cmd === "pty_rename");
    expect(renames[renames.length - 1]?.args).toEqual({ id: 3, name: null });
  });

  // jsdom has no implicit submission, so this holds what Enter relies on: the
  // box sits in a form whose own submit button is Save, and submitting that
  // form saves. The real-app tier presses the key (`terminals.test.ts`).
  it("saves a new name when its form is submitted, as Enter in the box does", async () => {
    render(<TerminalSessionsSection />);
    await rows();
    fireEvent.click(
      screen.getByRole("button", { name: "Rename hylla · zsh 3" }),
    );
    const box = screen.getByRole("textbox", {
      name: "New name for hylla · zsh 3",
    }) as HTMLInputElement;
    const form = box.form;
    expect(form).not.toBeNull();
    const submit = form?.querySelector('button[type="submit"]');
    expect(submit?.textContent).toBe("Save");
    fireEvent.change(box, { target: { value: "BY ENTER" } });
    await act(async () => {
      fireEvent.submit(form as HTMLFormElement);
    });
    expect(await screen.findByText("BY ENTER")).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(calls.find((c) => c.cmd === "pty_rename")?.args).toEqual({
      id: 3,
      name: "BY ENTER",
    });
  });

  // DL-660 item 2: a terminal a person closes is closed on every device, and
  // the confirm says that, not a tab that may stay.
  it("says the terminal closes on every device before it is closed", async () => {
    render(<TerminalSessionsSection />);
    await rows();
    fireEvent.click(
      screen.getByRole("button", { name: "Close hylla · zsh 3" }),
    );
    const dialog = await screen.findByRole("alertdialog");
    const said = within(dialog).getByText(/everything running in it/);
    expect(said.textContent).toBe(
      "Its shell ends, and so does everything running in it. Unsaved work in it is lost. It closes on every device.",
    );
  });

  // The phone's tab of it then says it was closed, not that it went missing.
  it("marks a terminal it closed as closed here, and only once it closed", async () => {
    render(<TerminalSessionsSection />);
    await rows();
    refuse = "pty_end: refused";
    fireEvent.click(
      screen.getByRole("button", { name: "Close hylla · zsh 3" }),
    );
    fireEvent.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", {
        name: "Close terminal",
      }),
    );
    await screen.findByRole("alert");
    expect(takeClosedHere(COMPUTER, 3)).toBe(false);

    refuse = null;
    fireEvent.click(
      screen.getByRole("button", { name: "Close hylla · claude 7" }),
    );
    fireEvent.click(
      within(await screen.findByRole("alertdialog")).getByRole("button", {
        name: "Close terminal",
      }),
    );
    await waitFor(() =>
      expect(screen.getAllByTestId("terminal-session-row")).toHaveLength(1),
    );
    // On this computer only: its numbers mean nothing on another.
    expect([
      takeClosedHere("another computer", 7),
      takeClosedHere(COMPUTER, 7),
    ]).toEqual([false, true]);
  });

  it("shows a long name on one line, whole on hover, with every action still there", async () => {
    const long = `HYLLA ${"x".repeat(114)}`;
    held = [terminal(3, { name: long })];
    render(<TerminalSessionsSection />);
    const [row] = await rows();
    const name = within(row).getByTestId("terminal-session-name");
    expect(name.textContent).toBe(long);
    expect(name.getAttribute("title")).toBe(long);
    expect(name.className).toContain("truncate");
    for (const action of ["Rename", "Reset", "Close"]) {
      expect(
        within(row).getByRole("button", { name: `${action} ${long}` }),
      ).toBeTruthy();
    }
  });

  it("names the declared limit when a name is too long", async () => {
    render(<TerminalSessionsSection />);
    await rows();
    refuse =
      "a terminal's name may be at most 120 characters (`terminal.sessions` `name_max_chars` in settings.db); this one has 121";
    fireEvent.click(
      screen.getByRole("button", { name: "Rename hylla · zsh 3" }),
    );
    fireEvent.change(screen.getByRole("textbox"), {
      target: { value: "x".repeat(121) },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
    });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("at most 120 characters");
    expect(screen.getByRole("textbox")).toBeTruthy();
  });

  it("says in plain words when the list cannot be read; the desktop's own words go to the log", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const raw =
      "pty_sessions: the terminal service at /data/sessions.sock did not answer: Connection refused (os error 61)";
    mockIPC((cmd) => {
      if (cmd === "pty_sessions") throw raw;
      return null;
    });
    render(<TerminalSessionsSection />);
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Could not list the terminals");
    expect(alert.textContent).toContain(
      "The terminal service could not be read. Try Refresh.",
    );
    expect(alert.textContent).not.toContain("os error");
    expect(logged).toHaveBeenCalledWith(
      "[hylla] could not list the terminals:",
      raw,
    );
    vi.restoreAllMocks();
  });

  it("says out loud when an action is refused, naming the terminal", async () => {
    render(<TerminalSessionsSection />);
    await rows();
    refuse = "terminal desktop-3 has ended; there is nothing to reset";
    await act(async () => {
      fireEvent.click(
        screen.getByRole("button", { name: "Reset hylla · zsh 3" }),
      );
    });
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Could not reset “hylla · zsh 3”");
    expect(alert.textContent).toContain("nothing to reset");
  });

  describe("what it said about a terminal goes once it no longer holds", () => {
    const said = () => screen.getByTestId("terminal-sessions-said").textContent;

    async function resetZsh() {
      await act(async () => {
        fireEvent.click(
          screen.getByRole("button", { name: "Reset hylla · zsh 3" }),
        );
      });
      await waitFor(() => expect(said()).toMatch(/^Reset “hylla · zsh 3”/));
    }

    async function refusedRename() {
      refuse = "a terminal's name may not hold U+202E";
      fireEvent.click(
        screen.getByRole("button", { name: "Rename hylla · zsh 3" }),
      );
      fireEvent.change(screen.getByRole("textbox"), {
        target: { value: "‮evil" },
      });
      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
      });
      expect((await screen.findByRole("alert")).textContent).toContain(
        "Could not rename “hylla · zsh 3”",
      );
      refuse = null;
    }

    const cancel = () =>
      fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    const refresh = async () => {
      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
      });
    };

    /** Terminal `id` ended somewhere else: a tab, the phone, its shell. */
    const closedElsewhere = async (id: number) => {
      held = held.filter((t) => t.id !== id);
      await act(async () => {
        await refreshTerminalNames();
      });
    };

    it("on Cancel", async () => {
      render(<TerminalSessionsSection />);
      await rows();
      await resetZsh();
      fireEvent.click(
        screen.getByRole("button", { name: "Rename hylla · zsh 3" }),
      );
      cancel();
      expect(said()).toBe("");

      await refusedRename();
      cancel();
      expect(screen.queryByRole("alert")).toBeNull();
    });

    it("on Refresh", async () => {
      render(<TerminalSessionsSection />);
      await rows();
      await resetZsh();
      await refresh();
      expect(said()).toBe("");

      await refusedRename();
      await refresh();
      expect(screen.queryByRole("alert")).toBeNull();
    });

    it("when that terminal closes, and not when another does", async () => {
      render(<TerminalSessionsSection />);
      await rows();
      await resetZsh();
      // Control: another terminal closing leaves what was said of this one.
      await closedElsewhere(7);
      expect(screen.getAllByTestId("terminal-session-row")).toHaveLength(1);
      expect(said()).toMatch(/^Reset “hylla · zsh 3”/);
      await closedElsewhere(3);
      expect(said()).toBe("");

      held = [terminal(3)];
      await act(async () => {
        await refreshTerminalNames();
      });
      await rows();
      await refusedRename();
      await closedElsewhere(3);
      expect(screen.queryByRole("alert")).toBeNull();
    });

    it("when that terminal's shell ends", async () => {
      render(<TerminalSessionsSection />);
      await rows();
      await resetZsh();
      held = held.map((t) => (t.id === 3 ? { ...t, ended: 0 } : t));
      await act(async () => {
        await refreshTerminalNames();
      });
      expect(said()).toBe("");
    });
  });

  // A finger needs 44 pt; the desktop's pointer keeps the small buttons.
  it("on the phone every button here is the touch size, and on the desktop none is", async () => {
    const touchSized = (b: HTMLElement) =>
      (b.getAttribute("class") ?? "")
        .split(/\s+/)
        .includes("h-(--touch-target)");
    const sizes = async () => {
      render(<TerminalSessionsSection />);
      const [first] = await rows();
      const inRow = within(first).getAllByRole("button");
      fireEvent.click(within(first).getByRole("button", { name: /^Rename/ }));
      const inForm = within(first).getAllByRole("button");
      const refresh = screen.getByRole("button", { name: "Refresh" });
      const all = [...inRow, ...inForm, refresh].map(touchSized);
      cleanup();
      return all;
    };
    const desktop = await sizes();
    vi.stubEnv("MODE", "mobile");
    try {
      const phone = await sizes();
      expect({
        desktop: desktop.every((t) => !t),
        phone: phone.every((t) => t),
        count: phone.length,
      }).toEqual({ desktop: true, phone: true, count: 6 });
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it("an ended terminal says so, and cannot be reset", async () => {
    held = [terminal(4, { ended: 0, command: null, folder: null })];
    render(<TerminalSessionsSection />);
    const [row] = await rows();
    expect(within(row).getByText("Ended (exit 0)")).toBeTruthy();
    expect(
      (within(row).getByRole("button", { name: /^Reset/ }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
  });
});

describe("the words a row uses", () => {
  it("reads spans at a glance", () => {
    expect(
      [0, 59_999, 60_000, 3_599_999, 3_600_000, 90_061_000].map(span),
    ).toEqual(["0s", "59s", "1m", "59m", "1h 0m", "1d 1h"]);
  });

  it("names the program and folder, or what it cannot", () => {
    expect(runsLine(terminal(1, { command: "claude" }))).toBe(
      "claude in hylla",
    );
    expect(runsLine(terminal(1, { command: null, folder: null }))).toBe(
      "Nothing it can name",
    );
    expect(
      timesLine(terminal(1, { startedMs: 0, outputMs: null }), 61_000),
    ).toBe("started 1m ago");
  });
});
