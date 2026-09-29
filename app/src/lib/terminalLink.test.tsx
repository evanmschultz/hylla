// @vitest-environment jsdom

import { setLinkStatus } from "@/lib/remote/linkStatus";
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type LinkedTerminal,
  mirrorTabs,
  openLinkedTerminal,
  pendingTerminal,
  requestTerminal,
  settleTerminal,
  skipLaunchMirror,
  useOpenLinkedTerminal,
} from "./terminalLink";

afterEach(() => {
  cleanup();
  const left = pendingTerminal();
  if (left !== null) settleTerminal(left);
  setLinkStatus("connecting");
});

function deps(over: Partial<Parameters<typeof openLinkedTerminal>[2]> = {}) {
  return {
    tabs: [
      { id: 1, sessionId: null },
      { id: 2, sessionId: 9 },
    ],
    list: vi.fn(async () => [
      { id: 9, shell_pid: 900 },
      { id: 11, shell_pid: 1100 },
    ]),
    show: vi.fn(),
    attach: vi.fn(),
    ...over,
  };
}

describe("opening a tapped desktop terminal", () => {
  it("shows the tab already mirroring it", async () => {
    const d = deps();
    expect(await openLinkedTerminal(9, 900, d)).toBe("shown");
    expect(d.show).toHaveBeenCalledWith(2);
    expect(d.attach).not.toHaveBeenCalled();
  });

  it("mirrors it in a new tab when the desktop still has it", async () => {
    const d = deps();
    expect(await openLinkedTerminal(11, 1100, d)).toBe("attached");
    expect(d.attach).toHaveBeenCalledWith(11);
    expect(d.show).not.toHaveBeenCalled();
  });

  it("says gone, and opens nothing, when the desktop closed it", async () => {
    for (const d of [deps(), deps({ list: vi.fn(async () => []) })]) {
      expect(await openLinkedTerminal(12, 1200, d)).toBe("gone");
      expect(d.attach).not.toHaveBeenCalled();
      expect(d.show).not.toHaveBeenCalled();
    }
  });

  it("does not show a mirror tab of a terminal the desktop closed", async () => {
    const d = deps({ list: vi.fn(async () => [{ id: 11, shell_pid: 1100 }]) });
    expect(await openLinkedTerminal(9, 900, d)).toBe("gone");
    expect(d.show).not.toHaveBeenCalled();
  });

  // The push names the shell as well as the id: an id another shell holds now
  // is not the terminal the push was about.
  it("refuses an id a different shell holds now", async () => {
    for (const [id, pid] of [
      [9, 901],
      [11, 900],
    ]) {
      const d = deps();
      expect(await openLinkedTerminal(id, pid, d)).toBe("stale");
      expect(d.attach).not.toHaveBeenCalled();
      expect(d.show).not.toHaveBeenCalled();
    }
  });

  // Other terminals coming and going, or the desktop app handing its shells
  // to a newer build, never makes a live shell's push stale.
  it("opens the same shell whatever else the desktop lists", async () => {
    const d = deps({
      list: vi.fn(async () => [
        { id: 3, shell_pid: 30 },
        { id: 11, shell_pid: 1100 },
        { id: 40, shell_pid: 4000 },
      ]),
    });
    expect(await openLinkedTerminal(11, 1100, d)).toBe("attached");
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

function Opener({ open }: { open: (l: LinkedTerminal) => Promise<void> }) {
  useOpenLinkedTerminal(true, open);
  return null;
}

describe("useOpenLinkedTerminal", () => {
  it("waits for the link to the computer, then opens the tap once", async () => {
    const open = vi.fn(async (_linked: LinkedTerminal) => {});
    render(<Opener open={open} />);
    act(() => requestTerminal(9, 900));
    expect(open).not.toHaveBeenCalled();
    expect(pendingTerminal()?.id).toBe(9);

    await act(async () => setLinkStatus("live"));
    expect(open).toHaveBeenCalledTimes(1);
    expect(open.mock.calls[0][0]).toMatchObject({ id: 9, pid: 900 });
    expect(pendingTerminal()).toBeNull();

    await act(async () => setLinkStatus("lost"));
    await act(async () => setLinkStatus("live"));
    expect(open).toHaveBeenCalledTimes(1);
  });
});
