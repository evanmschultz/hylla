// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// Where the cover hands the keyboard when it goes, watched; the pool is
// otherwise the real one. No pane is drawn here, so no grid's own focus
// moves in between what a test does.
vi.mock("./lib/rendererPool", async (real) => ({
  ...(await real<typeof import("./lib/rendererPool")>()),
  focusSlotOnShow: vi.fn(),
}));

/** Every command the page sent the computer, with its arguments. */
const sent = vi.hoisted(() => [] as [string, unknown][]);

// The terminal sessions module listens for the desktop's events as it loads;
// Tauri's own IPC mock answers at the true boundary.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(
    (cmd, args) => {
      if (!cmd.startsWith("plugin:")) sent.push([cmd, args]);
      return cmd === "remote_sessions" ? [] : null;
    },
    { shouldMockEvents: true },
  );
});

const { ShellEnded, ShellEndedCover } = await import("./ShellEnded");
const session = await import("./lib/useTerminalSession");
const { focusSlotOnShow } = await import("./lib/rendererPool");

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  vi.mocked(focusSlotOnShow).mockClear();
  sent.length = 0;
});

// The cover hands the keyboard to its terminal as it goes only when the
// keyboard was on it then: never when it never got there, never once it left.
describe("the keyboard as a cover goes", () => {
  const leafId = 9200;
  /** The cover over `leafId`, drawn; its one button. */
  const cover = () => {
    session.claimEndedShell(leafId, { kind: "ended", why: "stopped" });
    render(<ShellEnded leafId={leafId} />);
    return screen.getByRole("button", { name: "Start a new shell" });
  };
  const goes = () => act(() => session.disposeSession(leafId));
  const settled = () => act(() => Promise.resolve());

  it("hands the keyboard to the terminal when it goes with the keyboard on it", () => {
    cover().focus();
    goes();
    expect(vi.mocked(focusSlotOnShow)).toHaveBeenCalledExactlyOnceWith(leafId);
  });

  it("hands nothing over when the keyboard never reached it", () => {
    cover();
    goes();
    expect(vi.mocked(focusSlotOnShow)).not.toHaveBeenCalled();
  });

  it("hands nothing over once the keyboard left it for nowhere", async () => {
    const button = cover();
    button.focus();
    button.blur();
    await settled();
    goes();
    expect(vi.mocked(focusSlotOnShow)).not.toHaveBeenCalled();
  });

  // The check that the keyboard left waits for the leaving to finish; by
  // then this cover is gone, and the check must find nothing to look at.
  it("goes quietly when it is taken away as the keyboard leaves it", async () => {
    const errors: unknown[] = [];
    const queue = globalThis.queueMicrotask.bind(globalThis);
    vi.spyOn(globalThis, "queueMicrotask").mockImplementation((task) =>
      queue(() => {
        try {
          task();
        } catch (e) {
          errors.push(e);
        }
      }),
    );
    const button = cover();
    button.focus();
    act(() => {
      button.blur();
      session.disposeSession(leafId);
    });
    await settled();
    expect(errors).toEqual([]);
  });

  it("leaves no focus listener on the page once it is gone", () => {
    const added = vi.spyOn(document, "addEventListener");
    const removed = vi.spyOn(document, "removeEventListener");
    cover();
    goes();
    cleanup();
    const focus = (calls: unknown[][]) =>
      calls.filter(([type]) => type === "focusin" || type === "focusout");
    expect(focus(added.mock.calls).length).toBeGreaterThan(0);
    for (const [type, listener] of focus(added.mock.calls))
      expect(removed.mock.calls).toContainEqual([type, listener]);
  });
});

// DL-661 item 2: a saved tab nobody closed says its shell ended and why, and
// offers a new one; it never starts one itself.
describe("a saved terminal whose shell is gone", () => {
  it.each([
    ["restart", "This terminal's shell ended when the computer restarted."],
    [
      "stopped",
      "This terminal's shell ended when the terminal service stopped.",
    ],
  ] as const)("says why it ended (%s)", (why, words) => {
    const onStart = vi.fn();
    render(
      <ShellEndedCover
        notice={{ kind: "ended", why }}
        onStart={onStart}
        onTryAgain={() => {}}
      />,
    );
    expect(screen.getByRole("status").textContent).toContain(words);
    expect(screen.getByRole("status").textContent).toContain(
      "Nothing starts until you ask.",
    );
    expect(onStart).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Start a new shell" }));
    expect(onStart).toHaveBeenCalledTimes(1);
  });

  // DL-661 item 3: the read failed, so it says that, with the detail on request.
  it("says the running shells could not be read, with the detail on request", () => {
    render(
      <ShellEndedCover
        notice={{ kind: "unread", error: "terminal sessions on /x: refused" }}
        onStart={() => {}}
        onTryAgain={() => {}}
      />,
    );
    const status = screen.getByRole("status");
    expect(status.textContent).toContain(
      "Hylla could not read which shells are still running.",
    );
    expect(status.textContent).toContain("This tab is kept as it was.");
    const detail = screen.getByText("terminal sessions on /x: refused");
    expect(detail.closest("details")?.open).toBe(false);
    fireEvent.click(screen.getByText("Show the detail"));
    expect(detail.closest("details")?.open).toBe(true);
  });

  // The computer's list says the shell runs and only joining it failed: the
  // words say that, never that the shells could not be read.
  it("says a shell that still runs could not be joined, with Try again", () => {
    const onTryAgain = vi.fn();
    render(
      <ShellEndedCover
        notice={{
          kind: "unread",
          error: "pty_reattach: pty 3: size unreadable",
          running: true,
        }}
        onStart={() => {}}
        onTryAgain={onTryAgain}
      />,
    );
    const status = screen.getByRole("status");
    expect(status.textContent).toContain(
      "Hylla could not connect to this terminal's shell.",
    );
    expect(status.textContent).toContain("It is still running.");
    expect(status.textContent).not.toContain("could not read");
    expect(
      screen
        .getByText("pty_reattach: pty 3: size unreadable")
        .closest("details"),
    ).not.toBe(null);
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onTryAgain).toHaveBeenCalledTimes(1);
  });

  // Unread is not ended: its old shell may still be running, so the way on
  // is to read again, never a new shell beside one that may live.
  it("offers to read the shells again, never a new shell", () => {
    const onStart = vi.fn();
    const onTryAgain = vi.fn();
    render(
      <ShellEndedCover
        notice={{ kind: "unread", error: "refused" }}
        onStart={onStart}
        onTryAgain={onTryAgain}
      />,
    );
    expect(screen.queryByRole("button", { name: "Start a new shell" })).toBe(
      null,
    );
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect([onTryAgain.mock.calls.length, onStart.mock.calls.length]).toEqual([
      1, 0,
    ]);
  });

  it("says it is reading while a read is under way, and takes no second press", () => {
    const onTryAgain = vi.fn();
    render(
      <ShellEndedCover
        notice={{ kind: "unread", error: "refused" }}
        onStart={() => {}}
        onTryAgain={onTryAgain}
        reading
      />,
    );
    const button = screen.getByRole("button", { name: "Reading…" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
  });

  // The desktop's Try again reads the shells once at a time, and says so until
  // that read ends; the cover says which kind it is for whoever reads the page.
  it("on the desktop, says it is reading until the window's read ends", async () => {
    const { onShellsAgain } = await import("./lib/reattach");
    let done = () => {};
    const stop = onShellsAgain(
      () =>
        new Promise<void>((r) => {
          done = r;
        }),
    );
    const leafId = 9102;
    session.claimEndedShell(leafId, {
      kind: "unread",
      error: "pty_reattach: pty 3: size unreadable",
      running: true,
    });
    try {
      render(<ShellEnded leafId={leafId} />);
      expect(screen.getByTestId("shell-ended").getAttribute("data-ended")).toBe(
        "unread",
      );
      fireEvent.click(screen.getByRole("button", { name: "Try again" }));
      const reading = await screen.findByRole("button", { name: "Reading…" });
      expect((reading as HTMLButtonElement).disabled).toBe(true);
      done();
      await screen.findByRole("button", { name: "Try again" });
    } finally {
      stop();
      session.disposeSession(leafId);
    }
  });

  // The phone's view of a desktop tab whose shells the desktop could not read:
  // the old shell may still run there, so the phone asks the computer to read
  // again, as the desktop's own button does, and never offers a new shell
  // that would take the place of one that may live.
  it("on the phone, offers to read again through the link, never a new shell", async () => {
    vi.stubEnv("MODE", "mobile");
    const leafId = 9101;
    session.claimEndedShell(leafId, { kind: "unread", error: "refused" });
    try {
      render(<ShellEnded leafId={leafId} />);
      expect(screen.queryByRole("button", { name: "Start a new shell" })).toBe(
        null,
      );
      fireEvent.click(screen.getByRole("button", { name: "Try again" }));
      await waitFor(() =>
        expect(sent).toContainEqual(["remote_sessions", { readAgain: true }]),
      );
      expect(sent.map(([cmd]) => cmd)).not.toContain("pty_open");
    } finally {
      session.disposeSession(leafId);
    }
  });
});
