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
 * Importing the session module subscribes to nothing: about sixty modules
 * import it, the phone app and every test among them, and a subscription made
 * at import runs whenever the import happens to, bridge or none. The first
 * terminal a person opens subscribes, once.
 */
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering(() => null));
installTerminalHost();
await import("./useTerminalSession");

describe("the agent run listener", () => {
  it("is not started by importing the session module", async () => {
    await new Promise((r) => setTimeout(r, 0));
    expect(ipc.listening("hylla:agent-signal")).toBe(0);
  });

  it("is started once by the terminals that need it", async () => {
    const one = await mountSession(1);
    await vi.waitFor(() => expect(ipc.listening("hylla:agent-signal")).toBe(1));
    const two = await mountSession(2);
    await new Promise((r) => setTimeout(r, 0));
    expect(ipc.listening("hylla:agent-signal")).toBe(1);
    one.close();
    two.close();
  });
});
