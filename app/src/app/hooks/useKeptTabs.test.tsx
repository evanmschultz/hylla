// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs/lib/useTabs";
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

/** Every command the page sent the desktop, in order. */
const sent = vi.hoisted(() => [] as { cmd: string; args: unknown }[]);

// The desktop answers at the true boundary, Tauri's own IPC mock, and its
// events travel the same way.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(
    (cmd, args) => {
      sent.push({ cmd, args });
      return cmd === "pty_sessions" ? [] : null;
    },
    { shouldMockEvents: true },
  );
});

const { emit } = await import("@tauri-apps/api/event");
const { hearOpenedElsewhere, OPENED_EVENT } = await import(
  "@/modules/terminal/lib/openedElsewhere"
);
const session = await import("@/modules/terminal/lib/useTerminalSession");
const { usePublishKeptTabs, useTerminalsOpenedElsewhere } = await import(
  "./useTerminalsElsewhere"
);

/** A desktop tab whose one pane was restored on terminal 7. */
const tab = {
  id: 3,
  kind: "terminal",
  spaceId: "s",
  title: "zsh",
  cwd: "/Users/evan/workspace",
  activeLeafId: 30,
  paneTree: { kind: "leaf", id: 30, pty: 7 },
} as unknown as Tab;

const kept = () =>
  sent
    .filter((c) => c.cmd === "pty_kept_set")
    .map((c) => (c.args as { tabs: unknown }).tabs);

afterEach(() => {
  cleanup();
  session.disposeSession(30);
  sent.length = 0;
});

// DL-661, proof 4 H7: the desktop keeps a tab whose shell ended with nobody
// closing it, and hands it to the computer so every phone lists it too.
describe("the desktop's kept tabs", () => {
  it("are handed to the computer as they change, and not again when nothing did", async () => {
    session.claimEndedShell(30, { kind: "ended", why: "stopped" });
    const hook = renderHook(({ tabs }) => usePublishKeptTabs(true, tabs), {
      initialProps: { tabs: [tab] },
    });
    await waitFor(() =>
      expect(kept()).toEqual([[{ id: 7, name: "workspace", why: "stopped" }]]),
    );
    hook.rerender({ tabs: [tab] });
    session.disposeSession(30);
    await waitFor(() =>
      expect(kept()).toEqual([
        [{ id: 7, name: "workspace", why: "stopped" }],
        [],
      ]),
    );
  });

  // A phone's "Start a new shell" names the kept terminal: the shell goes into
  // the tab that kept it, and no new tab opens beside it.
  it("take a shell a phone started in their place, and no new tab", async () => {
    await hearOpenedElsewhere();
    session.claimEndedShell(30, { kind: "ended", why: "stopped" });
    const adopted: number[] = [];
    renderHook(() =>
      useTerminalsOpenedElsewhere(true, (pty) => adopted.push(pty), {
        current: [tab],
      }),
    );
    await emit(OPENED_EVENT, { id: 12, shellPid: 1200, replaces: 7 });
    await emit(OPENED_EVENT, { id: 13, shellPid: 1300 });
    await waitFor(() => expect(adopted).toEqual([13]));
  });
});
