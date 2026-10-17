// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// The terminal sessions module listens for the desktop's events as it loads;
// Tauri's own IPC mock answers at the true boundary.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

const { ShellEndedCover } = await import("./ShellEnded");

afterEach(cleanup);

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
      <ShellEndedCover notice={{ kind: "ended", why }} onStart={onStart} />,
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

  // The phone cannot ask the computer to read again; its tab keeps the one
  // way on it has.
  it("with no way to read again, still offers a new shell", () => {
    render(
      <ShellEndedCover
        notice={{ kind: "unread", error: "refused" }}
        onStart={() => {}}
      />,
    );
    expect(
      screen.getByRole("button", { name: "Start a new shell" }),
    ).toBeTruthy();
  });
});
