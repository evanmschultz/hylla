// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { createElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn(
  async (_cmd: string, _args?: unknown, _opts?: unknown) => null as unknown,
);
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown, opts?: unknown) =>
    invoke(cmd, args, opts),
  transformCallback: () => 1,
}));

type LeaseHandler = (event: { payload: unknown }) => void;
const listeners = new Map<string, LeaseHandler>();
const unlistened: string[] = [];
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, handler: LeaseHandler) => {
    listeners.set(event, handler);
    return () => {
      unlistened.push(event);
      listeners.delete(event);
    };
  },
}));

const PTY = 9;
const LEASE_EVENT = "remote://pty-lease";
/** `Held`'s Display in `src-tauri/src/modules/remote/share.rs`. */
const HELD = `session_held: pty ${PTY} is being typed on by "simulator" (connection 3); remote_pty_take_over moves the lease here`;

const quiet = {
  onData: () => {},
  onSize: () => {},
  onReplayBegin: () => {},
  onClose: () => {},
};

async function attached(device: string) {
  const { desktopSession } = await import(
    "@/modules/sidebar/lib/desktopSession"
  );
  const { attachRemote } = await import("./lib/remote-bridge");
  const { TypingLockBar } = await import("./TypingLockBar");
  const { connection, lease } = desktopSession(device);
  const seen: string[] = [];
  const pty = attachRemote(
    { connection, sessionId: PTY, lease },
    {
      ...quiet,
      onData: (b) => seen.push(new TextDecoder().decode(b)),
    },
  );
  render(createElement(TypingLockBar, { lease }));
  await waitFor(() => expect(listeners.has(LEASE_EVENT)).toBe(true));
  return { pty, seen, lease };
}

beforeEach(() => {
  vi.resetModules();
  invoke.mockReset();
  listeners.clear();
  unlistened.length = 0;
});

afterEach(() => {
  cleanup();
});

describe("desktop session typing lock", () => {
  it("a refused typist sees the holder and Take over calls remote_pty_take_over", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "pty_write") throw HELD;
      if (cmd === "remote_pty_take_over") {
        return {
          holder: { device: "iPhone", connection: 5 },
          previous: { device: "simulator", connection: 3 },
        };
      }
      return null;
    });
    const { pty, seen } = await attached("iPhone");

    await act(() => pty.write("ls\r"));
    const bar = await screen.findByRole("status", { name: /typing lock/i });
    expect(bar.textContent).toMatch(/simulator is typing/i);
    // The refusal is the bar's to show, not raw text in the terminal.
    expect(seen.join("")).not.toContain("session_held");

    fireEvent.click(screen.getByRole("button", { name: /take over/i }));
    await waitFor(() =>
      expect(invoke.mock.calls.map(([c]) => c)).toContain(
        "remote_pty_take_over",
      ),
    );
    const call = invoke.mock.calls.find(([c]) => c === "remote_pty_take_over");
    expect(call?.[1]).toEqual({ id: PTY });
    // Our own take-over notice arrives too; it must not make us read-only.
    act(() =>
      listeners.get(LEASE_EVENT)?.({
        payload: {
          id: PTY,
          holder: { device: "iPhone", connection: 5 },
          previous: { device: "simulator", connection: 3 },
        },
      }),
    );
    await waitFor(() =>
      expect(screen.queryByRole("status", { name: /typing lock/i })).toBe(null),
    );
  });

  it("the previous holder sees a read-only notice when another device takes over", async () => {
    invoke.mockResolvedValue(null);
    const { pty } = await attached("simulator");
    await act(() => pty.write("one\r"));

    act(() =>
      listeners.get(LEASE_EVENT)?.({
        payload: {
          id: PTY,
          holder: { device: "iPhone", connection: 5 },
          previous: { device: "simulator", connection: 3 },
        },
      }),
    );

    const bar = await screen.findByRole("status", { name: /typing lock/i });
    expect(bar.textContent).toMatch(/iPhone took over/i);
    expect(bar.textContent).toMatch(/read-only/i);
    expect(screen.getByRole("button", { name: /take over/i })).toBeTruthy();
  });

  it("a take-over notice for another session changes nothing", async () => {
    invoke.mockResolvedValue(null);
    await attached("simulator");

    act(() =>
      listeners.get(LEASE_EVENT)?.({
        payload: {
          id: PTY + 1,
          holder: { device: "iPhone", connection: 5 },
          previous: null,
        },
      }),
    );

    expect(screen.queryByRole("status", { name: /typing lock/i })).toBe(null);
  });

  it("a failed take-over is shown as an error, never silently", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "pty_write") throw HELD;
      if (cmd === "remote_pty_take_over") throw "the desktop went away";
      return null;
    });
    const { pty } = await attached("iPhone");
    await act(() => pty.write("x"));
    fireEvent.click(await screen.findByRole("button", { name: /take over/i }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/the desktop went away/);
  });

  it("ending the session stops listening for lease notices", async () => {
    invoke.mockResolvedValue(null);
    const { pty } = await attached("iPhone");
    await act(() => pty.close());
    await waitFor(() => expect(unlistened).toEqual([LEASE_EVENT]));
  });
});
