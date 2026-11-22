// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import {
  DesktopIpc,
  DesktopMirror,
  DesktopShells,
  dropOrphanedStyleSheets,
  installTerminalHost,
  it,
  mountSession,
} from "@/modules/terminal/terminalBoundary.test-support";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, vi } from "vitest";

vi.mock(
  "@xterm/addon-webgl",
  () => import("@/modules/terminal/terminalBoundary.test-support"),
);
const ipc = new DesktopIpc().install();
installTerminalHost();
const session = await import("@/modules/terminal/lib/useTerminalSession");
const { useTabCloseGuards } = await import("./useTabCloseGuards");
const { usePreferencesStore } = await import("@/modules/settings/preferences");
let leaf = 7000;
let busy = false;
let end: () => unknown = () => null;

beforeEach(() => {
  busy = false;
  end = () => null;
  const shells = new DesktopShells(ipc);
  const answer = shells.answering(() => null);
  ipc.reset((cmd, args) => {
    if (cmd === "pty_has_foreground_process") return busy;
    if (cmd === "pty_end") return end();
    return answer(cmd, args);
  });
  usePreferencesStore.setState({
    terminalShell: "",
    terminalReplayRingBytes: 65_536,
  });
});
afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  dropOrphanedStyleSheets();
});

function guard(
  ids: number[],
  remote?: Extract<Tab, { kind: "terminal" }>["remote"],
) {
  const tab: Tab = {
    id: 1,
    kind: "terminal",
    title: "Terminal",
    spaceId: "default",
    activeLeafId: ids[0],
    remote,
    paneTree:
      ids.length === 1
        ? { kind: "leaf", id: ids[0] }
        : {
            kind: "split",
            id: 99,
            dir: "row",
            sizes: [50, 50],
            children: ids.map((id) => ({ kind: "leaf" as const, id })),
          },
  };
  const disposeTab = vi.fn();
  const disposePane = vi.fn();
  type GuardProps = {
    tabs: Tab[];
    onTab?: typeof disposeTab;
    onPane?: typeof disposePane;
    omitPane?: boolean;
  };
  const hook = renderHook<ReturnType<typeof useTabCloseGuards>, GuardProps>(
    ({
      tabs,
      onTab = disposeTab,
      onPane = disposePane,
      omitPane = false,
    }: {
      tabs: Tab[];
      onTab?: typeof disposeTab;
      onPane?: typeof disposePane;
      omitPane?: boolean;
    }) =>
      useTabCloseGuards({
        tabs,
        disposeTab: onTab,
        disposePane: omitPane ? undefined : onPane,
      }),
    {
      initialProps: {
        tabs: [
          tab,
          { id: 2, kind: "graph", title: "Graph", spaceId: "default" },
        ] as Tab[],
      },
    },
  );
  return { ...hook, disposeTab, disposePane, tab };
}
const otherTab: Tab = {
  id: 2,
  kind: "graph",
  title: "Graph",
  spaceId: "default",
};
function topology(tab: Tab, ids: number[]): Tab {
  if (tab.kind !== "terminal") throw new Error("expected terminal");
  return {
    ...tab,
    activeLeafId: ids[0],
    paneTree:
      ids.length === 1
        ? { kind: "leaf", id: ids[0] }
        : {
            kind: "split",
            id: 99,
            dir: "row",
            sizes: [50, 50],
            children: ids.map((id) => ({ kind: "leaf" as const, id })),
          },
  };
}
const ends = () => ipc.calls.filter((c) => c.cmd === "pty_end");

describe("explicit terminal close", () => {
  it("finds a non-first terminal tab and its pane behind other tabs", async () => {
    const ids = [leaf++, leaf++];
    const m = await mountSession(ids[0]);
    const g = guard(ids);
    const preceding = topology({ ...g.tab, id: 3 }, [leaf++]);
    g.rerender({ tabs: [otherTab, preceding, g.tab] });
    await act(async () => g.result.current.handleClosePane(ids[0]));
    expect(ends().map((c) => c.args)).toEqual([{ id: m.pty }]);
    expect(g.disposePane).toHaveBeenCalledExactlyOnceWith(ids[0]);
    await act(async () => g.result.current.handleClose(1));
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("rejects a whole close if just one captured shell became stale", async () => {
    const ids = [leaf++, leaf++];
    await Promise.all(ids.map((id) => mountSession(id)));
    busy = true;
    const g = guard(ids);
    await act(async () => g.result.current.handleClose(1));
    await act(async () => session.respawnSession(ids[1]));
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toEqual([]);
    expect(g.disposeTab).not.toHaveBeenCalled();
  });

  for (const change of [
    "missing-pane",
    "sole-pane",
    "added-leaf",
    "replaced-leaf",
    "last-tab",
  ] as const) {
    it(`rejects a captured close after ${change}`, async () => {
      const ids = [leaf++, leaf++];
      await Promise.all(ids.map((id) => mountSession(id)));
      busy = true;
      const g = guard(ids);
      const pane = change === "missing-pane" || change === "sole-pane";
      await act(async () =>
        pane
          ? g.result.current.handleClosePane(ids[0])
          : g.result.current.handleClose(1),
      );
      expect(g.result.current.pendingTerminalCloseTab).toBe(1);
      const next =
        change === "missing-pane"
          ? [ids[1], leaf++]
          : change === "sole-pane"
            ? [ids[0]]
            : change === "added-leaf"
              ? [...ids, leaf++]
              : change === "replaced-leaf"
                ? [ids[0], leaf++]
                : ids;
      g.rerender({
        tabs:
          change === "last-tab" ? [g.tab] : [topology(g.tab, next), otherTab],
      });
      await act(async () => g.result.current.confirmTerminalClose());
      expect(ends()).toEqual([]);
      expect(g.disposeTab).not.toHaveBeenCalled();
      expect(g.disposePane).not.toHaveBeenCalled();
    });
  }

  it("clears an end error during retry and releases the latch after failure and success", async () => {
    const id = leaf++;
    await mountSession(id);
    const g = guard([id]);
    end = () => {
      throw "desktop refused";
    };
    await act(async () => g.result.current.handleClose(1));
    expect(g.result.current.terminalCloseError).toBe(
      "Could not close terminal: desktop refused",
    );
    let resolve!: () => void;
    end = () =>
      new Promise<void>((done) => {
        resolve = done;
      });
    let closing!: Promise<void>;
    await act(async () => {
      closing = g.result.current.handleClose(1);
    });
    expect(ends()).toHaveLength(2);
    expect(g.result.current.terminalCloseError).toBeNull();
    await act(async () => {
      resolve();
      await closing;
    });
    end = () => null;
    await act(async () => g.result.current.handleClose(1));
    expect(ends()).toHaveLength(3);
    expect(g.disposeTab).toHaveBeenCalledTimes(2);
  });

  it("rechecks topology before ending the next shell", async () => {
    const ids = [leaf++, leaf++];
    const mounted = await Promise.all(ids.map((id) => mountSession(id)));
    let resolve!: () => void;
    end = () =>
      new Promise<void>((done) => {
        resolve = done;
      });
    const g = guard(ids);
    let closing!: Promise<void>;
    await act(async () => {
      closing = g.result.current.handleClose(1);
    });
    expect(ends().map((c) => c.args)).toEqual([{ id: mounted[0].pty }]);
    g.rerender({ tabs: [topology(g.tab, [...ids, leaf++]), otherTab] });
    await act(async () => {
      resolve();
      await closing;
    });
    expect(ends().map((c) => c.args)).toEqual([{ id: mounted[0].pty }]);
    expect(g.disposeTab).not.toHaveBeenCalled();
  });

  for (const pane of [false, true]) {
    it(`does not ask about a stale ${pane ? "pane" : "tab"} after a busy reply`, async () => {
      const ids = [leaf++, leaf++];
      await mountSession(ids[0]);
      let resolve!: (value: boolean) => void;
      const shells = new DesktopShells(ipc);
      const answer = shells.answering(() => null);
      ipc.reset((cmd, args) =>
        cmd === "pty_has_foreground_process"
          ? new Promise<boolean>((done) => {
              resolve = done;
            })
          : answer(cmd, args),
      );
      const g = guard(pane ? ids : [ids[0]]);
      let closing!: Promise<void>;
      await act(async () => {
        closing = pane
          ? g.result.current.handleClosePane(ids[0])
          : g.result.current.handleClose(1);
      });
      g.rerender({ tabs: [otherTab] });
      await act(async () => {
        resolve(true);
        await closing;
      });
      expect(g.result.current.pendingTerminalCloseTab).toBeNull();
      expect(ends()).toEqual([]);
      expect(g.disposeTab).not.toHaveBeenCalled();
      expect(g.disposePane).not.toHaveBeenCalled();
    });
  }

  it("asks if only one of several leaves is busy", async () => {
    const ids = [leaf++, leaf++];
    const mounted = await Promise.all(ids.map((id) => mountSession(id)));
    const shells = new DesktopShells(ipc);
    const answer = shells.answering(() => null);
    ipc.reset((cmd, args) =>
      cmd === "pty_has_foreground_process"
        ? (args as { id: number }).id === mounted[1].pty
        : answer(cmd, args),
    );
    const g = guard(ids);
    await act(async () => g.result.current.handleClose(1));
    expect(g.result.current.pendingTerminalCloseTab).toBe(1);
    expect(ends()).toEqual([]);
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends().map((c) => c.args)).toEqual(
      mounted.map((m) => ({ id: m.pty })),
    );
  });

  it("ignores an unknown pane and confirmation without a pending close", async () => {
    const ids = [leaf++, leaf++];
    const g = guard(ids);
    await act(async () => g.result.current.handleClosePane(leaf++));
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ipc.calls).toEqual([]);
    expect(g.disposeTab).not.toHaveBeenCalled();
    expect(g.disposePane).not.toHaveBeenCalled();
    expect(g.result.current.terminalCloseError).toBeNull();
  });

  it("routes the sole pane through tab close", async () => {
    const id = leaf++;
    const m = await mountSession(id);
    const g = guard([id]);
    await act(async () => g.result.current.handleClosePane(id));
    expect(ends().map((c) => c.args)).toEqual([{ id: m.pty }]);
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
    expect(g.disposePane).not.toHaveBeenCalled();
  });

  it("reports the missing optional pane disposer without disposing the tab", async () => {
    const ids = [leaf++, leaf++];
    await mountSession(ids[0]);
    const g = guard(ids);
    g.rerender({ tabs: [g.tab, otherTab], omitPane: true });
    await act(async () => g.result.current.handleClosePane(ids[0]));
    expect(g.result.current.terminalCloseError).toBe(
      "Could not close terminal: pane close is not available",
    );
    expect(g.disposeTab).not.toHaveBeenCalled();
    expect(g.disposePane).not.toHaveBeenCalled();
  });

  for (const pane of [false, true]) {
    it(`uses rerendered tabs and disposal callbacks for ${pane ? "pane" : "tab"} close and confirm`, async () => {
      const ids = [leaf++, leaf++];
      await mountSession(ids[0]);
      const g = guard([leaf++]);
      const tab = topology({ ...g.tab, id: 3 }, pane ? ids : [ids[0]]);
      const onTab = vi.fn();
      const onPane = vi.fn();
      g.rerender({ tabs: [otherTab, tab], onTab, onPane });
      busy = true;
      await act(async () =>
        pane
          ? g.result.current.handleClosePane(ids[0])
          : g.result.current.handleClose(3),
      );
      expect(g.result.current.pendingTerminalCloseTab).toBe(3);
      const newestTab = vi.fn();
      const newestPane = vi.fn();
      g.rerender({
        tabs: [otherTab, tab],
        onTab: newestTab,
        onPane: newestPane,
      });
      await act(async () => g.result.current.confirmTerminalClose());
      expect(pane ? newestPane : newestTab).toHaveBeenCalledExactlyOnceWith(
        pane ? ids[0] : 3,
      );
      expect(onTab).not.toHaveBeenCalled();
      expect(onPane).not.toHaveBeenCalled();
      expect(g.disposeTab).not.toHaveBeenCalled();
      expect(g.disposePane).not.toHaveBeenCalled();
    });
  }

  for (const change of ["both", "session", "connection"] as const) {
    it(`rejects remote-to-local metadata change (${change}) with the mounted remote retained`, async () => {
      const desktop = new DesktopMirror(ipc, (cmd) =>
        cmd === "pty_has_foreground_process" ? true : null,
      );
      const connection = await desktop.connection();
      const id = leaf++;
      const remote = { connection, sessionId: 881 };
      await mountSession(id, { remote });
      const g = guard([id], remote);
      await act(async () => g.result.current.handleClose(1));
      expect(g.result.current.pendingTerminalCloseTab).toBe(1);
      if (g.tab.kind !== "terminal") throw new Error("expected terminal");
      const next =
        change === "both"
          ? undefined
          : change === "session"
            ? { connection, sessionId: 882 }
            : { connection: await desktop.connection(), sessionId: 881 };
      g.rerender({ tabs: [{ ...g.tab, remote: next }, otherTab] });
      await act(async () => g.result.current.confirmTerminalClose());
      expect(ends()).toEqual([]);
      expect(g.disposeTab).not.toHaveBeenCalled();
    });
  }

  it("checks and ends a cold remote tab that has never mounted", async () => {
    const desktop = new DesktopMirror(ipc, (cmd) =>
      cmd === "pty_has_foreground_process" ? true : null,
    );
    const connection = await desktop.connection();
    const g = guard([leaf++], { connection, sessionId: 185 });
    await act(async () => g.result.current.handleClose(1));
    expect(
      ipc.calls
        .filter((c) => c.cmd === "pty_has_foreground_process")
        .map((c) => c.args),
    ).toEqual([{ id: 185 }]);
    expect(g.result.current.pendingTerminalCloseTab).toBe(1);
    expect(g.disposeTab).not.toHaveBeenCalled();
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toEqual([{ cmd: "pty_end", args: { id: 185 } }]);
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("does not confirm a stale question after reconciliation removed its tab", async () => {
    const id = leaf++;
    await mountSession(id);
    busy = true;
    const g = guard([id]);
    await act(async () => g.result.current.handleClose(1));
    g.rerender({
      tabs: [{ id: 2, kind: "graph", title: "Graph", spaceId: "default" }],
    });
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toHaveLength(0);
    expect(g.disposeTab).not.toHaveBeenCalled();
  });

  it("does not remove a replacement tab after the old end RPC finishes", async () => {
    const id = leaf++;
    await mountSession(id);
    let resolve!: () => void;
    end = () =>
      new Promise<void>((done) => {
        resolve = done;
      });
    const g = guard([id]);
    let closing!: Promise<void>;
    await act(async () => {
      closing = g.result.current.handleClose(1);
    });
    g.rerender({
      tabs: [
        {
          id: 1,
          kind: "terminal",
          title: "Replacement",
          spaceId: "default",
          activeLeafId: leaf,
          paneTree: { kind: "leaf", id: leaf++ },
        },
        { id: 2, kind: "graph", title: "Graph", spaceId: "default" },
      ],
    });
    await act(async () => {
      resolve();
      await closing;
    });
    expect(g.disposeTab).not.toHaveBeenCalled();
  });

  it("coalesces double clicks while the destructive RPC is pending", async () => {
    const id = leaf++;
    await mountSession(id);
    let resolve!: () => void;
    end = () =>
      new Promise<void>((done) => {
        resolve = done;
      });
    const g = guard([id]);
    let first!: Promise<void>;
    await act(async () => {
      first = g.result.current.handleClose(1);
      await g.result.current.handleClose(1);
    });
    expect(ends()).toHaveLength(1);
    expect(g.disposeTab).not.toHaveBeenCalled();
    await act(async () => {
      resolve();
      await first;
    });
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("does not end a same-leaf replacement shell from a stale question", async () => {
    const id = leaf++;
    const m = await mountSession(id);
    const original = m.pty;
    busy = true;
    const g = guard([id]);
    await act(async () => g.result.current.handleClose(1));
    expect(g.result.current.pendingTerminalCloseTab).toBe(1);
    await act(async () => session.respawnSession(id));
    expect(m.pty).not.toBe(original);
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toHaveLength(0);
    expect(g.disposeTab).not.toHaveBeenCalled();
    busy = false;
    await act(async () => g.result.current.handleClose(1));
    expect(ends()).toEqual([{ cmd: "pty_end", args: { id: m.pty } }]);
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("does not remove a same-leaf replacement after the old end RPC finishes", async () => {
    const id = leaf++;
    const m = await mountSession(id);
    const original = m.pty;
    let resolve!: () => void;
    end = () =>
      new Promise<void>((done) => {
        resolve = done;
      });
    const g = guard([id]);
    let closing!: Promise<void>;
    await act(async () => {
      closing = g.result.current.handleClose(1);
    });
    expect(ends()).toEqual([{ cmd: "pty_end", args: { id: original } }]);
    await act(async () => session.respawnSession(id));
    expect(m.pty).not.toBe(original);
    await act(async () => {
      resolve();
      await closing;
    });
    expect(g.disposeTab).not.toHaveBeenCalled();
  });

  it("does not remove a leaf whose first shell is still opening", async () => {
    let resolve!: (id: number) => void;
    const shells = new DesktopShells(ipc);
    const answer = shells.answering(() => null);
    ipc.reset((cmd, args) => {
      if (cmd === "pty_open") {
        const id = answer(cmd, args) as number;
        return new Promise<number>((done) => {
          resolve = () => done(id);
        });
      }
      if (cmd === "pty_has_foreground_process") return false;
      if (cmd === "pty_end") return null;
      return answer(cmd, args);
    });
    const id = leaf++;
    await mountSession(id, { shell: false });
    await vi.waitFor(() => expect(resolve).toBeTypeOf("function"));
    const g = guard([id]);
    await act(async () => g.result.current.handleClose(1));
    expect(g.disposeTab).not.toHaveBeenCalled();
    expect(ends()).toHaveLength(0);
    await act(async () => resolve(0));
    await vi.waitFor(() => expect(session.ptyIdForLeaf(id)).not.toBeNull());
    await act(async () => g.result.current.handleClose(1));
    expect(ends()).toEqual([
      { cmd: "pty_end", args: { id: session.ptyIdForLeaf(id) } },
    ]);
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("removes the tab when the ended shell reports its exit before the end reply", async () => {
    const shells = new DesktopShells(ipc);
    const answer = shells.answering(() => null);
    ipc.reset((cmd, args) => {
      if (cmd === "pty_end") {
        shells.exit((args as { id: number }).id, 0);
        return null;
      }
      return answer(cmd, args);
    });
    const id = leaf++;
    const m = await mountSession(id);
    const original = m.pty;
    const g = guard([id]);
    await act(async () => g.result.current.handleClose(1));
    expect(ends()).toEqual([{ cmd: "pty_end", args: { id: original } }]);
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("does not authorize a replacement while the foreground check is pending", async () => {
    const id = leaf++;
    const m = await mountSession(id);
    const original = m.pty;
    let checked!: (busy: boolean) => void;
    const shells = new DesktopShells(ipc, 200);
    const answer = shells.answering(() => null);
    ipc.reset((cmd, args) => {
      if (cmd === "pty_has_foreground_process")
        return new Promise<boolean>((done) => {
          checked = done;
        });
      if (cmd === "pty_end") return null;
      return answer(cmd, args);
    });
    const g = guard([id]);
    let closing!: Promise<void>;
    await act(async () => {
      closing = g.result.current.handleClose(1);
    });
    expect(checked).toBeTypeOf("function");
    await act(async () => session.respawnSession(id));
    expect(m.pty).not.toBe(original);
    await act(async () => {
      checked(false);
      await closing;
    });
    expect(ends()).toHaveLength(0);
    expect(g.disposeTab).not.toHaveBeenCalled();
  });

  it("does not end a same-leaf split replacement from a stale question", async () => {
    const ids = [leaf++, leaf++];
    const m = await mountSession(ids[0]);
    const original = m.pty;
    busy = true;
    const g = guard(ids);
    await act(async () => g.result.current.handleClosePane(ids[0]));
    expect(g.result.current.pendingTerminalCloseTab).toBe(1);
    await act(async () => session.respawnSession(ids[0]));
    expect(m.pty).not.toBe(original);
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toHaveLength(0);
    expect(g.disposePane).not.toHaveBeenCalled();
  });

  it("does not end a newly claimed restore from a stale question", async () => {
    const id = leaf++;
    session.claimRestoredPty(id, 301);
    busy = true;
    const g = guard([id]);
    await act(async () => g.result.current.handleClose(1));
    expect(g.result.current.pendingTerminalCloseTab).toBe(1);
    session.claimRestoredPty(id, 302);
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toHaveLength(0);
    expect(g.disposeTab).not.toHaveBeenCalled();
    session.disposeSession(id);
  });

  it("does not end a replacement remote connection with the same session id", async () => {
    const desktop = new DesktopMirror(ipc, (cmd) =>
      cmd === "pty_has_foreground_process" ? true : null,
    );
    const connection = await desktop.connection();
    const replacement = await desktop.connection();
    expect(replacement).not.toBe(connection);
    const id = leaf++;
    const g = guard([id], { connection, sessionId: 186 });
    await act(async () => g.result.current.handleClose(1));
    g.rerender({
      tabs: [
        {
          id: 1,
          kind: "terminal",
          title: "Terminal",
          spaceId: "default",
          activeLeafId: id,
          paneTree: { kind: "leaf", id },
          remote: { connection: replacement, sessionId: 186 },
        },
        { id: 2, kind: "graph", title: "Graph", spaceId: "default" },
      ],
    });
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toHaveLength(0);
    expect(g.disposeTab).not.toHaveBeenCalled();
  });

  it("does not end a replacement remote session from a stale question", async () => {
    const desktop = new DesktopMirror(ipc, (cmd) =>
      cmd === "pty_has_foreground_process" ? true : null,
    );
    const connection = await desktop.connection();
    const id = leaf++;
    const g = guard([id], { connection, sessionId: 186 });
    await act(async () => g.result.current.handleClose(1));
    g.rerender({
      tabs: [
        {
          id: 1,
          kind: "terminal",
          title: "Replacement",
          spaceId: "default",
          activeLeafId: id,
          paneTree: { kind: "leaf", id },
          remote: { connection, sessionId: 187 },
        },
        { id: 2, kind: "graph", title: "Graph", spaceId: "default" },
      ],
    });
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toHaveLength(0);
    expect(g.disposeTab).not.toHaveBeenCalled();
  });

  it("checks and ends every unmounted restored leaf, not just the selected pane", async () => {
    const ids = [leaf++, leaf++];
    session.claimRestoredPty(ids[0], 188);
    session.claimRestoredPty(ids[1], 189);
    const g = guard(ids);
    await act(async () => g.result.current.handleClose(1));
    expect(
      ipc.calls
        .filter((c) => c.cmd === "pty_has_foreground_process")
        .map((c) => c.args),
    ).toEqual([{ id: 188 }, { id: 189 }]);
    expect(ends().map((c) => c.args)).toEqual([{ id: 188 }, { id: 189 }]);
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
    ids.forEach(session.disposeSession);
  });

  it("waits for the destructive RPC before removing an idle tab", async () => {
    const id = leaf++;
    const m = await mountSession(id);
    let resolve!: () => void;
    end = () =>
      new Promise<void>((done) => {
        resolve = done;
      });
    const g = guard([id]);
    let closing!: Promise<void>;
    await act(async () => {
      closing = g.result.current.handleClose(1);
    });
    expect(ends()).toEqual([{ cmd: "pty_end", args: { id: m.pty } }]);
    expect(g.disposeTab).not.toHaveBeenCalled();
    await act(async () => {
      resolve();
      await closing;
    });
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("asks for a running process; cancel ends nothing, confirm ends all leaves", async () => {
    const ids = [leaf++, leaf++];
    const mounted = await Promise.all(ids.map((id) => mountSession(id)));
    busy = true;
    const g = guard(ids);
    await act(async () => g.result.current.handleClose(1));
    expect(g.result.current.pendingTerminalCloseTab).toBe(1);
    expect(ends()).toHaveLength(0);
    act(() => g.result.current.cancelTerminalClose());
    expect(ends()).toHaveLength(0);
    await act(async () => g.result.current.handleClose(1));
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends().map((c) => c.args)).toEqual(
      mounted.map((m) => ({ id: m.pty })),
    );
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("keeps the tab and reports the end error", async () => {
    const id = leaf++;
    await mountSession(id);
    end = () => {
      throw new Error("desktop refused close");
    };
    const g = guard([id]);
    await act(async () => g.result.current.handleClose(1));
    expect(g.disposeTab).not.toHaveBeenCalled();
    expect(g.result.current.terminalCloseError).toContain(
      "desktop refused close",
    );
  });

  it("runs split-pane close through the same process question", async () => {
    const ids = [leaf++, leaf++];
    const m = await mountSession(ids[0]);
    busy = true;
    const g = guard(ids);
    await act(async () => g.result.current.handleClosePane(ids[0]));
    expect(g.result.current.pendingTerminalCloseTab).toBe(1);
    expect(ends()).toHaveLength(0);
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toEqual([{ cmd: "pty_end", args: { id: m.pty } }]);
    expect(g.disposePane).toHaveBeenCalledExactlyOnceWith(ids[0]);
    expect(g.disposeTab).not.toHaveBeenCalled();
  });

  it("checks and ends the phone mirror's desktop session, not its socket", async () => {
    const desktop = new DesktopMirror(ipc, (cmd) => {
      if (cmd === "pty_has_foreground_process") return true;
      return null;
    });
    const connection = await desktop.connection();
    const id = leaf++;
    await mountSession(id, { remote: { connection, sessionId: 83 } });
    const g = guard([id]);
    await act(async () => g.result.current.handleClose(1));
    expect(g.result.current.pendingTerminalCloseTab).toBe(1);
    expect(ends()).toHaveLength(0);
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toEqual([{ cmd: "pty_end", args: { id: 83 } }]);
    expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(1);
    expect(connection.state).not.toBe("closed");
  });

  it("keeps the phone view until its end RPC succeeds, and keeps it on refusal", async () => {
    const desktop = new DesktopMirror(ipc, (cmd) =>
      cmd === "pty_end" ? end() : null,
    );
    const connection = await desktop.connection();
    const id = leaf++;
    await mountSession(id, { remote: { connection, sessionId: 84 } });
    let refuse!: (e: Error) => void;
    end = () =>
      new Promise<void>((_resolve, reject) => {
        refuse = reject;
      });
    const g = guard([id]);
    let closing!: Promise<void>;
    await act(async () => {
      closing = g.result.current.handleClose(1);
    });
    expect(ends()).toEqual([{ cmd: "pty_end", args: { id: 84 } }]);
    expect(g.disposeTab).not.toHaveBeenCalled();
    await act(async () => {
      refuse(new Error("phone link refused"));
      await closing;
    });
    expect(g.disposeTab).not.toHaveBeenCalled();
    expect(g.result.current.terminalCloseError).toContain("phone link refused");
    expect(connection.state).not.toBe("closed");
  });

  it("does not end a shell when its view is disposed by lifecycle cleanup", async () => {
    const id = leaf++;
    await mountSession(id);
    session.disposeSession(id);
    expect(ends()).toHaveLength(0);
  });

  it("keeps a split pane when the end RPC fails", async () => {
    const ids = [leaf++, leaf++];
    await mountSession(ids[0]);
    end = () => {
      throw new Error("pane end refused");
    };
    const g = guard(ids);
    await act(async () => g.result.current.handleClosePane(ids[0]));
    expect(g.disposePane).not.toHaveBeenCalled();
    expect(g.disposeTab).not.toHaveBeenCalled();
    expect(g.result.current.terminalCloseError).toContain("pane end refused");
  });

  it("checks and ends a restored shell before its leaf is mounted", async () => {
    const id = leaf++;
    session.claimRestoredPty(id, 94);
    busy = true;
    const g = guard([id]);
    await act(async () => g.result.current.handleClose(1));
    expect(g.result.current.pendingTerminalCloseTab).toBe(1);
    await act(async () => g.result.current.confirmTerminalClose());
    expect(ends()).toEqual([{ cmd: "pty_end", args: { id: 94 } }]);
    session.disposeSession(id);
  });
});

describe("a file with unsaved changes closed on purpose", () => {
  const PATH = "/w/notes.txt";
  const file: Tab = {
    id: 5,
    kind: "editor",
    title: "notes.txt",
    spaceId: "default",
    path: PATH,
    dirty: true,
    preview: false,
  };

  /** The file open with a recovery copy kept, as a quit or a pause leaves it. */
  async function kept() {
    const { DeviceDrafts } = await import("@/lib/deviceDrafts");
    const { installDeviceDrafts } = await import("@/lib/fieldDraft");
    const { MemoryRecoveryStore } = await import(
      "@/lib/fieldDraft.test-support"
    );
    const drafts = await import("@/modules/editor/lib/drafts");
    const recovery = new MemoryRecoveryStore();
    recovery.epoch = 1;
    installDeviceDrafts(DeviceDrafts.loaded(recovery, 1));
    drafts.writeDraft(PATH, "kept edit");
    const disposeTab = vi.fn();
    const hook = renderHook(() =>
      useTabCloseGuards({ tabs: [file, otherTab], disposeTab }),
    );
    return {
      ...hook,
      disposeTab,
      copy: () => drafts.readDraft(PATH)?.content ?? null,
      uninstall: () => installDeviceDrafts(null),
    };
  }

  it("keeps no recovery copy once the close question is answered", async () => {
    const g = await kept();
    try {
      await act(async () => g.result.current.handleClose(5));
      expect(g.result.current.pendingCloseTab).toBe(5);
      // Asked, not answered: the copy is still the only one.
      expect(g.copy()).toBe("kept edit");
      act(() => g.result.current.confirmClose());
      expect(g.copy()).toBeNull();
      expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(5);
    } finally {
      g.uninstall();
    }
  });

  it("keeps no recovery copy once a file deleted from disk is closed", async () => {
    const g = await kept();
    try {
      act(() => g.result.current.handlePathDeleted(PATH));
      expect(g.result.current.pendingDeleteTabs).toEqual([5]);
      expect(g.copy()).toBe("kept edit");
      act(() => g.result.current.confirmDeleteClose());
      expect(g.copy()).toBeNull();
      expect(g.disposeTab).toHaveBeenCalledExactlyOnceWith(5);
    } finally {
      g.uninstall();
    }
  });
});
