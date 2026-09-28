// @vitest-environment jsdom

import {
  pendingTerminal,
  requestTerminal,
  settleTerminal,
} from "@/lib/terminalLink";
import { useSpaces } from "@/modules/spaces/lib/useSpaces";
import type { Tab } from "@/modules/tabs";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { act, cleanup, render } from "@testing-library/react";
import type { RefObject } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const desktop = vi.hoisted(() => ({
  sessions: [] as { id: number; shell_pid: number }[],
  lists: 0,
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    if (cmd !== "remote_sessions") throw new Error(`unexpected ${cmd}`);
    desktop.lists += 1;
    return desktop.sessions;
  }),
  transformCallback: vi.fn(() => 0),
}));
// The terminal module listens for agent signals as it loads.
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));

// Where the spaces store persists; the store itself runs for real.
vi.mock("@/modules/spaces/lib/store", () => ({
  deleteSpaceData: vi.fn(async () => {}),
  newSpaceId: vi.fn(() => "new"),
  saveActiveId: vi.fn(async () => {}),
  saveSpacesList: vi.fn(async () => {}),
}));

const toast = vi.hoisted(() => Object.assign(vi.fn(), { error: vi.fn() }));
vi.mock("sonner", () => ({ toast }));

import { TERMINAL_GONE } from "@/modules/notices/open";
import {
  useActivateTerminalTarget,
  usePhoneLaunchMirror,
} from "./useTerminalTargets";

const terminal = (id: number, leaf: number, extra: object = {}): Tab =>
  ({
    id,
    kind: "terminal",
    title: "api",
    paneTree: { kind: "leaf", id: leaf },
    activeLeafId: leaf,
    ...extra,
  }) as unknown as Tab;

beforeEach(() => {
  desktop.sessions = [
    { id: 9, shell_pid: 900 },
    { id: 11, shell_pid: 1100 },
  ];
  desktop.lists = 0;
  useSpaces.setState({ activeId: "a" });
});

afterEach(() => {
  cleanup();
  toast.mockClear();
  toast.error.mockClear();
  const left = pendingTerminal();
  if (left !== null) settleTerminal(left);
});

type Activate = (tabId: number, leafId: number) => boolean;

function Activator(props: {
  tabsRef: RefObject<Tab[]>;
  setActiveId: (id: number) => void;
  focusPane: (tabId: number, leafId: number) => void;
  out: { current: Activate | null };
}) {
  props.out.current = useActivateTerminalTarget(
    props.tabsRef,
    props.setActiveId,
    props.focusPane,
  );
  return null;
}

function mountActivator(tabs: Tab[]) {
  const tabsRef = { current: tabs };
  const setActiveId = vi.fn();
  const focusPane = vi.fn();
  const out: { current: Activate | null } = { current: null };
  render(
    <Activator
      tabsRef={tabsRef}
      setActiveId={setActiveId}
      focusPane={focusPane}
      out={out}
    />,
  );
  const activate = out.current;
  if (activate === null) throw new Error("the hook returned nothing");
  return { tabsRef, setActiveId, focusPane, activate };
}

describe("going to a notice's terminal", () => {
  it("switches to its space, then its tab and pane", () => {
    const m = mountActivator([terminal(42, 43, { spaceId: "b" })]);

    expect(m.activate(42, 43)).toBe(true);

    expect(useSpaces.getState().activeId).toBe("b");
    expect(m.setActiveId).toHaveBeenCalledWith(42);
    expect(m.focusPane).toHaveBeenCalledWith(42, 43);
    expect(toast.error).not.toHaveBeenCalled();
  });

  // The notice was raised while the terminal was open; the tabs it is checked
  // against are the ones open at the click.
  it("stays put and says so when the terminal closed after the notice", () => {
    const m = mountActivator([terminal(42, 43, { spaceId: "b" })]);
    m.tabsRef.current = [terminal(7, 8)];

    expect(m.activate(42, 43)).toBe(false);

    expect(useSpaces.getState().activeId).toBe("a");
    expect(m.setActiveId).not.toHaveBeenCalled();
    expect(m.focusPane).not.toHaveBeenCalled();
    expect(toast.error).toHaveBeenCalledWith(TERMINAL_GONE, expect.anything());
  });

  it("stays put when only the terminal's pane was closed", () => {
    const m = mountActivator([terminal(42, 44)]);

    expect(m.activate(42, 43)).toBe(false);

    expect(m.setActiveId).not.toHaveBeenCalled();
    expect(toast.error).toHaveBeenCalledWith(TERMINAL_GONE, expect.anything());
  });
});

function Mirror(props: {
  enabled: boolean;
  tabsRef: RefObject<Tab[]>;
  attach: (remote: RemoteTarget) => void;
}) {
  usePhoneLaunchMirror(props.enabled, props.tabsRef, props.attach, () => {});
  return null;
}

async function settled(): Promise<void> {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

describe("the phone's launch mirror", () => {
  it("attaches the desktop's newest terminal, once", async () => {
    const attach = vi.fn();
    const tabsRef = { current: [terminal(1, 2)] };
    const view = render(
      <Mirror enabled={true} tabsRef={tabsRef} attach={attach} />,
    );
    await settled();

    expect(attach).toHaveBeenCalledTimes(1);
    const remote = attach.mock.calls[0][0] as RemoteTarget;
    expect(remote.sessionId).toBe(11);
    expect(remote.connection.state).toBe("authenticated");

    // A new attach callback is a new render of the App, not a new launch.
    const later = vi.fn();
    view.rerender(<Mirror enabled={true} tabsRef={tabsRef} attach={later} />);
    await settled();
    expect(attach).toHaveBeenCalledTimes(1);
    expect(later).not.toHaveBeenCalled();
  });

  it("waits until it is enabled", async () => {
    const attach = vi.fn();
    const tabsRef = { current: [terminal(1, 2)] };
    const view = render(
      <Mirror enabled={false} tabsRef={tabsRef} attach={attach} />,
    );
    await settled();
    expect(desktop.lists).toBe(0);
    expect(attach).not.toHaveBeenCalled();

    view.rerender(<Mirror enabled={true} tabsRef={tabsRef} attach={attach} />);
    await settled();
    expect(attach).toHaveBeenCalledTimes(1);
  });

  it("leaves launch alone when a tab already mirrors a desktop terminal", async () => {
    const attach = vi.fn();
    const tabsRef = {
      current: [terminal(1, 2), terminal(3, 4, { remote: { sessionId: 9 } })],
    };
    render(<Mirror enabled={true} tabsRef={tabsRef} attach={attach} />);
    await settled();

    expect(attach).not.toHaveBeenCalled();
  });

  it("leaves launch alone while a tapped push waits to open its own terminal", async () => {
    requestTerminal(9, 900);
    const attach = vi.fn();
    const tabsRef = { current: [terminal(1, 2)] };
    render(<Mirror enabled={true} tabsRef={tabsRef} attach={attach} />);
    await settled();

    expect(attach).not.toHaveBeenCalled();
  });

  // The listing awaits; a tab the boot restores meanwhile is read at the end.
  it("reads the tabs again after listing the desktop's terminals", async () => {
    const attach = vi.fn();
    const tabsRef = { current: [terminal(1, 2)] };
    let release: () => void = () => {};
    const gate = new Promise<void>((r) => {
      release = r;
    });
    const { invoke } = await import("@tauri-apps/api/core");
    vi.mocked(invoke).mockImplementationOnce(async () => {
      await gate;
      return desktop.sessions;
    });
    render(<Mirror enabled={true} tabsRef={tabsRef} attach={attach} />);
    tabsRef.current = [terminal(3, 4, { remote: { sessionId: 9 } })];
    release();
    await settled();

    expect(attach).not.toHaveBeenCalled();
  });
});
