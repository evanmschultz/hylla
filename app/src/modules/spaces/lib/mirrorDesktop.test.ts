import type { DesktopSessionInfo } from "@/modules/sidebar/lib/desktopSession";
import { describe, expect, it, vi } from "vitest";
import {
  type DesktopTab,
  goneDesktopTabs,
  newestDesktopSession,
  syncDesktopTabs,
} from "./mirrorDesktop";

function session(id: number): DesktopSessionInfo {
  return { id, cols: 80, rows: 24, shell_pid: 100 + id };
}

describe("mirroring the desktop on launch", () => {
  it("picks the newest session, never the first listed", () => {
    expect(
      newestDesktopSession([session(4), session(11), session(7)])?.id,
    ).toBe(11);
    expect(newestDesktopSession([])).toBe(null);
  });

  it("leaves a phone that already mirrors a live session alone", async () => {
    const attach = vi.fn();
    const drop = vi.fn();
    const id = await syncDesktopTabs({
      list: () => Promise.resolve([session(5)]),
      tabs: () => [tab(1, 5, 105)],
      attach,
      drop,
    });
    expect([id, attach.mock.calls.length, drop.mock.calls.length]).toEqual([
      null,
      0,
      0,
    ]);
  });

  it("opens no tab when the desktop has no session to mirror", async () => {
    const attach = vi.fn();
    const id = await syncDesktopTabs({
      list: () => Promise.resolve([]),
      tabs: () => [],
      attach,
      drop: vi.fn(),
    });
    expect([id, attach.mock.calls.length]).toEqual([null, 0]);
  });

  it("does not attach twice when a tab mirrored one while the list was in flight", async () => {
    const attach = vi.fn();
    let tabs: DesktopTab[] = [];
    const id = await syncDesktopTabs({
      list: () => {
        tabs = [tab(1, 5, 105)];
        return Promise.resolve([session(5)]);
      },
      tabs: () => tabs,
      attach,
      drop: vi.fn(),
    });
    expect([id, attach.mock.calls.length]).toEqual([null, 0]);
  });
});

function tab(tabId: number, sessionId: number, shellPid?: number): DesktopTab {
  return { tabId, sessionId, shellPid, name: `desktop ${sessionId}` };
}

describe("desktop tabs the desktop no longer has", () => {
  it("a tab whose session the desktop does not list is gone", () => {
    expect(
      goneDesktopTabs([tab(1, 1, 101), tab(2, 2, 102)], [session(1)]),
    ).toEqual([tab(2, 2, 102)]);
  });

  /** The desktop restarts its ids at 1, so the same number is another shell. */
  it("a tab whose number now belongs to another shell is gone", () => {
    expect(
      goneDesktopTabs([tab(1, 1, 999)], [session(1)]).map((t) => t.tabId),
    ).toEqual([1]);
  });

  it("a tab saved before the shell was recorded is judged by its number", () => {
    expect(goneDesktopTabs([tab(1, 1)], [session(1)])).toEqual([]);
  });

  it("drops the dead tabs, saying so, and keeps the live one", async () => {
    const drop = vi.fn();
    const attach = vi.fn();
    const out = await syncDesktopTabs({
      list: () => Promise.resolve([session(1)]),
      tabs: () => [tab(1, 1, 101), tab(2, 2, 102)],
      attach,
      drop,
    });
    expect({
      dropped: drop.mock.calls.map(([t]) => t.tabId),
      attached: attach.mock.calls.length,
      out,
    }).toEqual({ dropped: [2], attached: 0, out: null });
  });

  it("with every tab dead, mirrors the newest session before dropping them", async () => {
    const order: string[] = [];
    const out = await syncDesktopTabs({
      list: () => Promise.resolve([session(1), session(3)]),
      tabs: () => [tab(7, 2, 102)],
      attach: (s) => order.push(`attach ${s.id} pid ${s.shell_pid}`),
      drop: (t) => order.push(`drop ${t.tabId}`),
    });
    expect({ order, out }).toEqual({
      order: ["attach 3 pid 103", "drop 7"],
      out: 3,
    });
  });

  it("a phone with no desktop tab mirrors the newest, as on launch", async () => {
    const attach = vi.fn();
    const out = await syncDesktopTabs({
      list: () => Promise.resolve([session(2), session(5)]),
      tabs: () => [],
      attach,
      drop: vi.fn(),
    });
    expect([out, attach.mock.calls[0][0].id]).toEqual([5, 5]);
  });

  // F4: after the desktop restarts, the link comes back. A phone that shows
  // no desktop terminal, on the board say, stays where the person left it:
  // only launch, or a closed tab needing somewhere to land, opens one.
  it("on a link's return, a phone showing no desktop tab is left where it is", async () => {
    const attach = vi.fn();
    const out = await syncDesktopTabs({
      list: () => Promise.resolve([session(2), session(5)]),
      tabs: () => [],
      attach,
      drop: vi.fn(),
      launch: false,
    });
    expect([out, attach.mock.calls.length]).toEqual([null, 0]);
  });

  /**
   * The terminal service restarted: the desktop keeps the tab whose shell
   * ended (DL-661) and lists it, ended. The phone's tab on it is that same
   * tab, so it stays, and the phone stays on it rather than landing on the
   * board or on another terminal.
   */
  it("keeps a tab the desktop keeps ended, and mirrors nothing in its place", async () => {
    const kept: DesktopSessionInfo = {
      id: 2,
      cols: 0,
      rows: 0,
      shell_pid: 0,
      kept: { name: "workspace", why: "stopped" },
    };
    const attach = vi.fn();
    const drop = vi.fn();
    const out = await syncDesktopTabs({
      list: () => Promise.resolve([kept, session(5)]),
      tabs: () => [tab(1, 2, 102)],
      attach,
      drop,
    });
    expect({
      gone: goneDesktopTabs([tab(1, 2, 102)], [kept]),
      newest: newestDesktopSession([session(5), kept])?.id,
      onlyKept: newestDesktopSession([kept]),
      out,
      attached: attach.mock.calls.length,
      dropped: drop.mock.calls.length,
    }).toEqual({
      gone: [],
      newest: 5,
      onlyKept: null,
      out: null,
      attached: 0,
      dropped: 0,
    });
  });

  // A new shell started in the desktop's own kept tab: the desktop lists it
  // as taking that tab's place, and the phone's tab follows it there, as it
  // does when the phone starts it, never closing as if it were gone.
  it("a tab whose kept terminal a new shell took the place of follows it", async () => {
    const started: DesktopSessionInfo = { ...session(9), replaces: 2 };
    const order: string[] = [];
    const out = await syncDesktopTabs({
      list: () => Promise.resolve([started]),
      tabs: () => [tab(1, 2, 0)],
      attach: (s) => order.push(`attach ${s.id}`),
      drop: (t) => order.push(`drop ${t.tabId}`),
      follow: (t, s) => order.push(`follow ${t.tabId} to ${s.id}`),
    });
    expect({ order, out }).toEqual({ order: ["follow 1 to 9"], out: null });
  });

  // A tab opened on a kept terminal knows no shell (0). When the desktop reads
  // its shells after all and lists that terminal running, it is the same tab.
  it("a tab opened with no shell is judged by its number", () => {
    expect(goneDesktopTabs([tab(1, 2, 0)], [session(2)])).toEqual([]);
  });

  it("reads the tabs after the listing, not before it", async () => {
    let tabs: DesktopTab[] = [];
    const drop = vi.fn();
    await syncDesktopTabs({
      list: () => {
        tabs = [tab(4, 4, 104)];
        return Promise.resolve([session(1)]);
      },
      tabs: () => tabs,
      attach: vi.fn(),
      drop,
    });
    expect(drop.mock.calls.map(([t]) => t.tabId)).toEqual([4]);
  });
});
