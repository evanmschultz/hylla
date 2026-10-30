// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  installTerminalHost,
  mountSession,
} from "../terminalBoundary.test-support";

// The pool reads the platform once, at import.
vi.hoisted(() => {
  Object.defineProperty(window.navigator, "userAgent", {
    configurable: true,
    value:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
  });
});

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

/**
 * A pane that mirrors a desktop shell, as every phone pane does (DL-645 item
 * 1), still hears that shell's agent runs: its terminal id is the desktop's,
 * and the desktop sends the signals over the link.
 */
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering(() => null));
installTerminalHost();
await import("./useTerminalSession");
const { desktopSession } = await import("@/modules/sidebar/lib/desktopSession");

describe("a mirrored terminal", () => {
  it("starts the agent run listener too", async () => {
    const tab = await mountSession(1, {
      remote: { ...desktopSession("iPhone"), sessionId: 7 },
    });
    await vi.waitFor(() => expect(ipc.listening("hylla:agent-signal")).toBe(1));
    tab.close();
  });
});
