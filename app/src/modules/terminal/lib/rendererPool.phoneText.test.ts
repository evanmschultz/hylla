// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  installTerminalHost,
  mountSession,
  parsed,
} from "../terminalBoundary.test-support";
import { TEXT_LAYER_CLASS } from "./textLayer";

// The phone build's own terminals, from the renderer pool: the build is read
// as each grid is made, so it is the phone's before the first one is.
vi.hoisted(() => {
  vi.stubEnv("MODE", "mobile");
});

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));
// The text layer is the old way of selecting by touch: this file holds it.
vi.mock("./touchSelectionSwitch", () => ({ APP_DRAWS_TOUCH_SELECTION: false }));

const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering());

installTerminalHost();
const session = await import("./useTerminalSession");

afterEach(() => {
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
});

describe("a phone terminal from the pool", () => {
  it("carries its text over the grid for the system to select", async () => {
    const tab = await mountSession(1);
    shells.output(tab.pty, "phone text");
    await parsed(tab.term);
    const layer = tab.term.element?.querySelector(
      `.xterm-screen > .${TEXT_LAYER_CLASS}`,
    );
    expect(layer).not.toBeNull();
    await vi.waitFor(() =>
      expect(layer?.querySelector("[data-term-row]")?.textContent).toBe(
        "phone text",
      ),
    );
  });
});
