// @vitest-environment jsdom

/**
 * The agent bridge through the real route, the real notice send, the real
 * agent toast, the real system notice, the real window-focus hook, the real
 * managed-review check and real terminal sessions. Stood in: the desktop
 * across Tauri's IPC, the notification permission the webview's host
 * injects, and whether the document has focus.
 */

import { settleToasts } from "@/components/ui/sonner.test-support";
import type { NoticeOutcome } from "@/modules/notices/api";
import type { Tab } from "@/modules/tabs";
import {
  DesktopIpc,
  type IpcAnswer,
  installTerminalHost,
  layOutCells,
  renderPane,
} from "@/modules/terminal/terminalBoundary.test-support";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { Toaster, toast } from "sonner";
import { afterAll, afterEach, describe, expect, it, vi } from "vitest";

vi.mock(
  "@xterm/addon-webgl",
  () => import("@/modules/terminal/terminalBoundary.test-support"),
);

/** What the desktop answers; each test sets what it needs. */
const held = {
  outcome: {
    desktop: "system",
    desktopError: null,
    phone: "sent",
    phoneError: null,
    boardUnchecked: false,
  } as NoticeOutcome,
  /** The pty each next terminal the page opens is given. */
  ptys: [] as number[],
};

const desktop: IpcAnswer = (cmd) => {
  switch (cmd) {
    case "hylla_notice_post":
      return held.outcome;
    case "hylla_system_notice":
      return null;
    case "pty_open": {
      const id = held.ptys.shift();
      if (id === undefined) throw new Error("no pty was expected");
      return id;
    }
  }
  // The terminal's own plumbing (fonts, resize, focus), none of it judged here.
  return null;
};

// The webview's host grants notices before the page runs; jsdom has none.
Object.defineProperty(window, "Notification", {
  configurable: true,
  value: { permission: "granted" },
});
// The window starts behind another app; the desktop says when that changes.
vi.spyOn(document, "hasFocus").mockReturnValue(false);

// Installed before the modules load: the terminal sessions subscribe as they
// import.
const ipc = new DesktopIpc().install();
ipc.reset(desktop);
installTerminalHost();
layOutCells({ width: 8, height: 20 });

const { PRIVATE_TITLE } = await import("@/modules/notices/text");
const { BOARD_UNCHECKED } = await import("@/modules/notices/send");
const { usePreferencesStore } = await import("@/modules/settings/preferences");
const session = await import("@/modules/terminal/lib/useTerminalSession");
const { useAgentStore } = await import("../store/agentStore");
const { AgentNotificationsBridge } = await import("./AgentNotificationsBridge");

const SIGNAL = "hylla:agent-signal";
/** The pty the desktop gives the agent's terminal, and its pane. */
const PTY = 1;
const LEAF = 5;

afterEach(async () => {
  cleanup();
  act(() => {
    toast.dismiss();
  });
  for (const s of session.terminalDebugStats().sessions) {
    session.disposeSession(s.leafId);
  }
  useAgentStore.setState({ sessions: {}, notifications: [] });
  await new Promise((r) => setTimeout(r, 0));
  held.outcome = {
    desktop: "system",
    desktopError: null,
    phone: "sent",
    phoneError: null,
    boardUnchecked: false,
  };
  held.ptys = [];
  ipc.reset(desktop);
});
afterAll(settleToasts);

/** Every notice request the page handed the desktop. */
function posted(): Record<string, unknown>[] {
  return ipc
    .argsOf("hylla_notice_post")
    .map((a) => (a as { request: Record<string, unknown> }).request);
}

/** Every system notice the page asked the desktop to show. */
function banners(): unknown[] {
  return ipc.argsOf("hylla_system_notice");
}

/** The latest system notice asked for. */
function lastBanner(): unknown {
  const all = banners();
  return all[all.length - 1];
}

function tabs(extra: Record<string, unknown> = {}): Tab[] {
  return [
    {
      id: 2,
      kind: "terminal",
      title: "api",
      paneTree: { kind: "leaf", id: LEAF },
      activeLeafId: LEAF,
      ...extra,
    },
  ] as unknown as Tab[];
}

/**
 * A real terminal in the agent's pane, the bridge listening, and Codex
 * started in it. Returns how the desktop hands the page one more signal.
 */
async function started(
  t: Tab[],
): Promise<(payload: Record<string, unknown>) => void> {
  held.ptys.push(PTY);
  await renderPane({ leafId: LEAF });
  await waitFor(() => expect(session.ptyIdForLeaf(LEAF)).toBe(PTY));
  // The terminal's own modules listen too; the bridge adds one more.
  const before = ipc.listening(SIGNAL);
  render(
    <>
      <Toaster />
      <AgentNotificationsBridge tabs={t} activeId={9} onActivate={vi.fn()} />
    </>,
  );
  await waitFor(() => expect(ipc.listening(SIGNAL)).toBe(before + 1));
  const signal = (payload: Record<string, unknown>) =>
    act(() => ipc.emit(SIGNAL, payload));
  signal({ id: PTY, kind: "started", agent: "codex" });
  return signal;
}

describe("terminal attention as a notice", () => {
  it("a burst of attention marks for one waiting terminal is one notice, not one per mark", async () => {
    const signal = await started(tabs());

    // What `printf` of the hook's mark five times in a row produced in the
    // real lane app: five macOS notices and five phone pushes in 5 ms.
    for (let i = 0; i < 5; i++) signal({ id: PTY, kind: "attention" });

    expect(posted()).toHaveLength(1);
  });

  it("asks again only after the terminal's state changes", async () => {
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention" });
    signal({ id: PTY, kind: "working" });
    signal({ id: PTY, kind: "attention" });
    signal({ id: PTY, kind: "attention" });
    signal({ id: PTY, kind: "finished" });
    signal({ id: PTY, kind: "attention" });

    expect(posted()).toHaveLength(3);
  });

  it("in a private tab carries the fixed words and is marked private", async () => {
    const signal = await started(tabs({ private: true, title: "private" }));

    signal({ id: PTY, kind: "attention" });

    expect(posted()[0]).toMatchObject({
      kind: "attention",
      title: PRIVATE_TITLE.attention,
      body: "",
      private: true,
      target: { kind: "terminal", tabId: 2, leafId: LEAF, session: PTY },
    });
  });

  // The desktop skips the phone for an idle prompt a board question from the
  // same terminal already covered, so the page must say which wait it is.
  it("tells the desktop whether the wait is the agent's idle prompt", async () => {
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention", idle: true });
    signal({ id: PTY, kind: "working", idle: false });
    signal({ id: PTY, kind: "attention", idle: false });

    expect(posted().map((r) => [r.kind, r.idle])).toEqual([
      ["attention", true],
      ["attention", false],
    ]);
  });

  it("says the window's focus as the desktop last reported it", async () => {
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention" });
    act(() => ipc.emit("tauri://focus", null));
    signal({ id: PTY, kind: "working" });
    signal({ id: PTY, kind: "attention" });

    expect(posted().map((r) => r.windowFocused)).toEqual([false, true]);
  });

  it("shows the agent's own toast when the desktop keeps it in the app", async () => {
    held.outcome = { ...held.outcome, desktop: "in_app" };
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention" });

    expect(await screen.findByText("Codex needs your input")).toBeTruthy();
  });

  // The desktop could not read the board and pushed anyway: one plain line,
  // never the technical reason.
  it("says plainly when the phone was told without checking the board", async () => {
    held.outcome = { ...held.outcome, boardUnchecked: true };
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention", idle: true });

    const said = await screen.findByText(BOARD_UNCHECKED);
    expect(
      said.closest("[data-sonner-toast]")?.querySelector("[data-description]"),
    ).toBeNull();
  });
});

describe("the existing 'Coding agent notifications' switch", () => {
  afterEach(() => usePreferencesStore.setState({ agentNotifications: true }));

  // Someone who turned agent alerts off before Notices existed did not ask
  // for a terminal's wait to reach the desktop or the phone.
  it("turned off still silences a terminal waiting for the person", async () => {
    usePreferencesStore.setState({ agentNotifications: false });
    const signal = await started(tabs());

    signal({ id: PTY, kind: "attention" });
    signal({ id: PTY, kind: "finished" });
    await new Promise((r) => setTimeout(r, 0));

    expect(posted()).toEqual([]);
    expect(banners()).toEqual([]);
  });
});

describe("an agent's finished turn as a system banner", () => {
  it("names the agent and the tab, except for a private tab, and opens its terminal", async () => {
    const target = { kind: "terminal", tabId: 2, leafId: LEAF, session: PTY };
    let signal = await started(tabs());
    signal({ id: PTY, kind: "finished" });
    await waitFor(() =>
      expect(lastBanner()).toEqual({
        title: "Codex finished",
        body: "api",
        target,
      }),
    );
    cleanup();
    for (const s of session.terminalDebugStats().sessions) {
      session.disposeSession(s.leafId);
    }
    useAgentStore.setState({ sessions: {}, notifications: [] });

    signal = await started(tabs({ private: true, title: "prod-db" }));
    signal({ id: PTY, kind: "finished" });
    await waitFor(() => expect(banners()).toHaveLength(2));
    expect(lastBanner()).toEqual({
      title: PRIVATE_TITLE.agent_finished,
      body: "",
      target,
    });
    expect(JSON.stringify(lastBanner())).not.toMatch(/Codex|prod-db/);
  });
});
