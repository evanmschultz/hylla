// @vitest-environment jsdom

import { setLinkStatus } from "@/lib/remote/linkStatus";
import type { DesktopSessionInfo } from "@/modules/sidebar/lib/desktopSession";
import type { useTabs as UseTabs } from "@/modules/tabs/lib/useTabs";
import { mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, render, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  mirrorTabs,
  openLinkedTerminal,
  pendingTerminal,
  requestTerminal,
  settleTerminal,
  skipLaunchMirror,
  useOpenLinkedTerminal,
} from "./terminalLink";

/** Every command the page sent the desktop, events excluded, in order. */
let sent: string[] = [];
let sessions: DesktopSessionInfo[] = [];

// The desktop at the IPC boundary, installed once and before the tab modules
// load: they subscribe to desktop events as they load, and a later
// `mockIPC` would drop those subscriptions.
mockIPC(
  (cmd) => {
    sent.push(cmd);
    if (cmd === "remote_sessions") return sessions;
    throw new Error(`unanswered IPC command: ${cmd}`);
  },
  { shouldMockEvents: true },
);
const { desktopSession, listDesktopSessions } = await import(
  "@/modules/sidebar/lib/desktopSession"
);
const { useTabs } = await import("@/modules/tabs/lib/useTabs");

/** The shells the desktop holds, as `remote_sessions` reports them. */
function desktop(shells: [id: number, pid: number][]): void {
  sessions = shells.map(([id, shell_pid]) => ({
    id,
    shell_pid,
    cols: 80,
    rows: 24,
  }));
}

beforeEach(() => {
  sent = [];
  // The tapped-push path runs only in the phone build.
  vi.stubEnv("MODE", "mobile");
});

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
  const left = pendingTerminal();
  if (left !== null) settleTerminal(left);
  setLinkStatus("connecting");
});

type Tabs = ReturnType<typeof UseTabs>;

function attachWith(tabs: () => Tabs, pid: number) {
  return (sessionId: number) => {
    tabs().attachDesktopSessionTab({
      ...desktopSession("iPhone"),
      sessionId,
      shellPid: pid,
    });
  };
}

/** The phone's real tabs, wired to the link the way the App wires them. */
function phone() {
  const { result } = renderHook(() => useTabs());
  const tabs = () => result.current;
  const mirrors = () =>
    tabs().tabs.flatMap((t) =>
      t.kind === "terminal" && t.remote
        ? [{ tab: t.id, session: t.remote.sessionId }]
        : [],
    );
  // A tab already mirroring desktop session 9 (shell 900), then the person
  // went back to their own terminal.
  const home = tabs().activeId;
  act(() => attachWith(tabs, 900)(9));
  const mirror9 = mirrors()[0].tab;
  act(() => tabs().setActiveId(home));

  async function open(id: number, pid: number) {
    let out: Awaited<ReturnType<typeof openLinkedTerminal>> | undefined;
    await act(async () => {
      out = await openLinkedTerminal(id, pid, {
        tabs: mirrorTabs(tabs().tabs),
        list: listDesktopSessions,
        show: tabs().setActiveId,
        attach: attachWith(tabs, pid),
      });
    });
    return out;
  }
  return { tabs, mirrors, home, mirror9, open };
}

// DL-661: a tab the desktop keeps with its shell ended is still that tab, and
// its number is never handed out again. A push about it opens it, ended,
// never "restarted": no shell is listed for it, so no pid can match.
describe("opening a tapped terminal the desktop keeps ended", () => {
  it("opens its tab with no shell named, rather than calling it restarted", async () => {
    sessions = [
      {
        id: 11,
        shell_pid: 0,
        cols: 0,
        rows: 0,
        kept: { name: "api", why: "restart" },
      },
    ];
    const attached: [number, number][] = [];
    const out = await openLinkedTerminal(11, 1100, {
      tabs: [],
      list: listDesktopSessions,
      show: () => {},
      attach: (sessionId, shellPid) => attached.push([sessionId, shellPid]),
    });
    expect([out, attached]).toEqual(["attached", [[11, 0]]]);
  });
});

describe("opening a tapped desktop terminal", () => {
  it("shows the tab already mirroring it", async () => {
    desktop([
      [9, 900],
      [11, 1100],
    ]);
    const p = phone();
    expect(p.tabs().activeId).toBe(p.home);

    expect(await p.open(9, 900)).toBe("shown");
    expect(p.tabs().activeId).toBe(p.mirror9);
    expect(p.mirrors()).toEqual([{ tab: p.mirror9, session: 9 }]);
    // Control: the listing came from the desktop, over the link.
    expect(sent).toEqual(["remote_sessions"]);
  });

  it("mirrors it in a new tab when the desktop still has it", async () => {
    desktop([
      [9, 900],
      [11, 1100],
    ]);
    const p = phone();

    expect(await p.open(11, 1100)).toBe("attached");
    const added = p.mirrors().find((m) => m.session === 11);
    expect(added).toBeDefined();
    expect(p.tabs().activeId).toBe(added?.tab);
    const tab = p.tabs().tabs.find((t) => t.id === added?.tab);
    expect(tab?.kind === "terminal" && tab.remote?.shellPid).toBe(1100);
  });

  it("says gone, and opens nothing, when the desktop closed it", async () => {
    for (const shells of [
      [
        [9, 900],
        [11, 1100],
      ],
      [],
    ] as [number, number][][]) {
      desktop(shells);
      const p = phone();
      const before = p.tabs().tabs;
      expect(await p.open(12, 1200)).toBe("gone");
      expect(p.tabs().tabs).toBe(before);
      expect(p.tabs().activeId).toBe(p.home);
      cleanup();
    }
  });

  it("does not show a mirror tab of a terminal the desktop closed", async () => {
    desktop([[11, 1100]]);
    const p = phone();
    expect(await p.open(9, 900)).toBe("gone");
    expect(p.tabs().activeId).toBe(p.home);
  });

  // The push names the shell as well as the id: an id another shell holds now
  // is not the terminal the push was about.
  it("refuses an id a different shell holds now", async () => {
    for (const [id, pid] of [
      [9, 901],
      [11, 900],
    ]) {
      desktop([
        [9, 900],
        [11, 1100],
      ]);
      const p = phone();
      const before = p.tabs().tabs;
      expect(await p.open(id, pid)).toBe("stale");
      expect(p.tabs().tabs).toBe(before);
      expect(p.tabs().activeId).toBe(p.home);
      cleanup();
    }
  });

  // Other terminals coming and going, or the desktop app handing its shells
  // to a newer build, never makes a live shell's push stale.
  it("opens the same shell whatever else the desktop lists", async () => {
    desktop([
      [3, 30],
      [11, 1100],
      [40, 4000],
    ]);
    const p = phone();
    expect(await p.open(11, 1100)).toBe("attached");
    expect(p.mirrors().map((m) => m.session)).toEqual([9, 11]);
  });
});

describe("the launch mirror", () => {
  it("is skipped while a tapped push waits to open its own terminal", () => {
    const none = mirrorTabs([{ id: 1, kind: "terminal" }]);
    expect(skipLaunchMirror(none)).toBe(false);
    requestTerminal(9, 900);
    expect(skipLaunchMirror(none)).toBe(true);
    const tap = pendingTerminal();
    if (tap) settleTerminal(tap);
    expect(skipLaunchMirror(none)).toBe(false);
  });

  it("is skipped when a tab already mirrors a desktop terminal", () => {
    const tabs = mirrorTabs([
      { id: 1, kind: "terminal" },
      { id: 2, kind: "terminal", remote: { sessionId: 4 } },
    ]);
    expect(tabs).toEqual([
      { id: 1, sessionId: null },
      { id: 2, sessionId: 4 },
    ]);
    expect(skipLaunchMirror(tabs)).toBe(true);
  });
});

/** The phone shell's opener: the real tabs, the real listing over the link. */
function Phone({ seen }: { seen: { tabs: Tabs | null; results: string[] } }) {
  const tabs = useTabs();
  seen.tabs = tabs;
  useOpenLinkedTerminal(true, async ({ id, pid }) => {
    const result = await openLinkedTerminal(id, pid, {
      tabs: mirrorTabs(tabs.tabs),
      list: listDesktopSessions,
      show: tabs.setActiveId,
      attach: (sessionId) =>
        tabs.attachDesktopSessionTab({
          ...desktopSession("iPhone"),
          sessionId,
          shellPid: pid,
        }),
    });
    seen.results.push(result);
  });
  return null;
}

describe("useOpenLinkedTerminal", () => {
  it("waits for the link to the computer, then opens the tap once", async () => {
    desktop([[9, 900]]);
    const seen: { tabs: Tabs | null; results: string[] } = {
      tabs: null,
      results: [],
    };
    render(<Phone seen={seen} />);
    act(() => requestTerminal(9, 900));
    expect(sent).toEqual([]);
    expect(pendingTerminal()?.id).toBe(9);

    await act(async () => setLinkStatus("live"));
    expect(seen.results).toEqual(["attached"]);
    expect(sent).toEqual(["remote_sessions"]);
    const opened = seen.tabs?.tabs.find(
      (t) => t.kind === "terminal" && t.remote?.sessionId === 9,
    );
    expect(opened).toBeDefined();
    expect(seen.tabs?.activeId).toBe(opened?.id);
    expect(pendingTerminal()).toBeNull();

    await act(async () => setLinkStatus("lost"));
    await act(async () => setLinkStatus("live"));
    expect(seen.results).toEqual(["attached"]);
    expect(sent).toEqual(["remote_sessions"]);
  });
});
