// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn(
  async (_cmd: string, _args?: unknown, _opts?: unknown) => null as unknown,
);
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown, opts?: unknown) =>
    invoke(cmd, args, opts),
  transformCallback: () => 1,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async () => () => {},
}));

const PTY = 9;
/** `Held`'s Display in `src-tauri/src/modules/remote/share.rs`. */
const HELD = `session_held: pty ${PTY} is being typed on by "this Mac" (connection 0); retry_after_ms=200`;
/** `remote_pty_attach`'s reply: the desktop's size and its declared resend bound. */
const ATTACHED = { cols: 80, rows: 24, typingWaitLimitMs: 10_000 };

const quiet = {
  onData: () => {},
  onSize: () => {},
  onReplayBegin: () => {},
  onReplayEnd: () => {},
  onClose: () => {},
};

async function attached() {
  const { desktopSession } = await import(
    "@/modules/sidebar/lib/desktopSession"
  );
  const { attachRemote } = await import("./lib/remote-bridge");
  const { setLinkStatus } = await import("@/lib/remote/linkStatus");
  setLinkStatus("connecting");
  setLinkStatus("live");
  const { connection } = desktopSession("iPhone");
  const closes: unknown[] = [];
  const pty = attachRemote(
    { connection, sessionId: PTY },
    { ...quiet, onClose: (info, error) => closes.push(error ?? info) },
  );
  return { pty, closes, connection };
}

function writes(): unknown[][] {
  return invoke.mock.calls.filter((c) => c[0] === "pty_write");
}

beforeEach(() => {
  vi.resetModules();
  invoke.mockReset();
  invoke.mockImplementation(async (cmd: string) =>
    cmd === "remote_pty_attach" ? ATTACHED : null,
  );
});

afterEach(() => {
  vi.useRealTimers();
});

describe("typing into an attached desktop session", () => {
  it("keeps the terminal live through a hold and lands the keystroke itself", async () => {
    vi.useFakeTimers();
    const { pty, closes } = await attached();
    await vi.advanceTimersByTimeAsync(0);

    let refuse = true;
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "remote_pty_attach") return ATTACHED;
      if (cmd === "pty_write" && refuse) throw HELD;
      return null;
    });
    await pty.write("x");
    await vi.advanceTimersByTimeAsync(0);
    expect(writes()).toHaveLength(1);

    refuse = false;
    await vi.advanceTimersByTimeAsync(200);

    // Two attempts, no close: a hold is a wait, never a dead terminal.
    expect([writes().length, closes]).toEqual([2, []]);
  });
});
