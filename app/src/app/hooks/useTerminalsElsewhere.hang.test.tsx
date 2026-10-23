// @vitest-environment jsdom

import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const errors = vi.hoisted(() => [] as { title: string; detail: unknown }[]);
vi.mock("sonner", () => ({
  toast: {
    error: (title: string, opts?: { description?: unknown }) =>
      errors.push({ title, detail: opts?.description }),
  },
}));

// The desktop answers at the true boundary, Tauri's own IPC mock. Its terminal
// service is stuck: the list of terminals never comes back.
await import("@tauri-apps/api/mocks").then((mocks) => {
  mocks.mockWindows("main");
  mocks.mockIPC(
    (cmd) => (cmd === "pty_sessions" ? new Promise(() => {}) : null),
    { shouldMockEvents: true },
  );
});

const { emit } = await import("@tauri-apps/api/event");
const { hearOpenedElsewhere, OPENED_EVENT } = await import(
  "@/modules/terminal/lib/openedElsewhere"
);
const { TERMINAL_LIST_LIMIT_MS, useTerminalNames } = await import(
  "@/modules/terminal/lib/terminalNames"
);
const { useTerminalsOpenedElsewhere } = await import("./useTerminalsElsewhere");

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

/**
 * The tab a phone opens waits for the terminal's name. A service that never
 * answers must not keep the tab away for good: past a bound the tab comes, by
 * its number, and the person is told the names could not be read.
 */
describe("a tab for a terminal a phone opened, with the service stuck", () => {
  it("still comes, past a bound, and says the names could not be read", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    await hearOpenedElsewhere();
    const adopted: number[] = [];
    renderHook(() =>
      useTerminalsOpenedElsewhere(true, (pty) => adopted.push(pty), {
        current: [],
      }),
    );

    await emit(OPENED_EVENT, { id: 21, shellPid: 2100 });
    await vi.advanceTimersByTimeAsync(TERMINAL_LIST_LIMIT_MS - 100);
    const before = [...adopted];
    await vi.advanceTimersByTimeAsync(200);
    await vi.waitFor(() => expect(adopted).toEqual([21]));

    expect(before).toEqual([]);
    expect(useTerminalNames.getState().error).toMatch(/did not answer/);
    expect(errors.map((e) => e.title)).toEqual([
      "Could not read the terminals' names",
    ]);
    expect(String(errors[0].detail)).toMatch(/did not answer/);
  });
});
