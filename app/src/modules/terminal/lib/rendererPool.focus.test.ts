// @vitest-environment jsdom

import { cleanup } from "@testing-library/react";
import { Terminal } from "@xterm/xterm";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  installTerminalHost,
  mountSession,
} from "../terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

// Before the session module loads: it subscribes to the desktop as it does.
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering());

installTerminalHost();
const session = await import("./useTerminalSession");
const { getSlotForLeaf } = await import("./rendererPool");

/** Which leaf each terminal is showing. */
const leafOf = new Map<Terminal, number>();
/** Every focus xterm was asked for, by the leaf its terminal shows. */
const focusCalls = vi.spyOn(Terminal.prototype, "focus");
const focused = () =>
  focusCalls.mock.contexts.map((t) => leafOf.get(t as Terminal));

beforeEach(() => ipc.reset(shells.answering()));
afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  vi.unstubAllEnvs();
  focusCalls.mockClear();
});

/** A terminal tab coming on screen, the one its window shows. */
async function show(leafId: number) {
  const tab = await mountSession(leafId);
  leafOf.set(tab.term, leafId);
  return tab;
}

/** The pool unhides a new grid two frames on, then focuses it. */
const twoFrames = () =>
  new Promise<void>((r) =>
    requestAnimationFrame(() => requestAnimationFrame(() => r())),
  );

describe("a terminal coming on screen", () => {
  it("on the desktop, takes focus so typing starts at once", async () => {
    vi.stubEnv("MODE", "production");
    await show(11);
    await twoFrames();
    await twoFrames();
    expect(focused()).toContain(11);
  });

  it("on the phone, waits for a tap: focus would raise the keyboard", async () => {
    vi.stubEnv("MODE", "mobile");
    await show(12);
    await twoFrames();
    await twoFrames();
    expect(focused()).toEqual([]);
  });

  it("on the phone, coming back to a terminal waits for a tap too", async () => {
    vi.stubEnv("MODE", "mobile");
    const tab = await show(14);
    await twoFrames();
    /** The tab going out of sight; its idle grid is handed back. */
    const hide = async () => {
      tab.show(false);
      await vi.waitFor(() => expect(getSlotForLeaf(14)).toBeNull());
    };
    await hide();
    // The grid kept this leaf's screen, so it comes back the quick way.
    tab.show(true);
    expect(getSlotForLeaf(14)).not.toBeNull();
    await twoFrames();
    expect(focused()).toEqual([]);
    // Control: the desktop's way back focuses.
    vi.stubEnv("MODE", "production");
    await hide();
    tab.show(true);
    expect(focused()).toContain(14);
  });

  it("on the phone, a tap into it still focuses it", async () => {
    vi.stubEnv("MODE", "mobile");
    const tab = await show(13);
    tab.hook.result.current.focus();
    expect(focused()).toEqual([13]);
  });
});
