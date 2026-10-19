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
 * A desktop that refuses these subscriptions, as a capability that leaves an
 * event out refuses it. The refusal is said in the product's own words, and
 * never left as an unhandled rejection: vitest fails a file on one.
 */
const REFUSED = "event.listen not allowed on this window";
const REFUSED_EVENTS = new Set([
  "hylla:agent-signal",
  "hylla:pty-lost",
  "hylla:terminal-owner",
]);

// Before the imports below: the session module subscribes as it loads.
const said = vi.spyOn(console, "error").mockImplementation(() => {});
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering(() => null));
ipc.refuseListen = (event) => (REFUSED_EVENTS.has(event) ? REFUSED : null);

installTerminalHost();
await import("./useTerminalSession");
const owner = await import("./terminalOwner");

const told = (words: string) =>
  vi.waitFor(() => expect(said).toHaveBeenCalledWith(words, REFUSED));

describe("a desktop that refuses a listen", () => {
  it("says agent runs will not be heard", async () => {
    await told("[hylla] agent runs in terminals will not be heard:");
    expect(ipc.listening("hylla:agent-signal")).toBe(0);
  });

  it("says a lost shell will not be heard, and the shell still opens", async () => {
    const tab = await mountSession(1);
    await told("[hylla] a lost shell will not be heard:");
    expect(tab.pty).toBe(41);
    expect(ipc.listening("hylla:pty-lost")).toBe(0);
    tab.close();
  });

  it("says a change of owner will not be heard, and still reads the owner", async () => {
    const seen: unknown[] = [];
    const stop = owner.watchOwnership(9, (w) => seen.push(w));
    await told(
      "[hylla] a change of who holds this terminal will not be heard:",
    );
    await vi.waitFor(() => expect(seen).toEqual([null]));
    expect(ipc.argsOf("terminal_owner")).toContainEqual({ id: 9 });
    // Letting go after a refused listen is quiet: nothing more is said.
    const before = said.mock.calls.length;
    stop();
    await new Promise((r) => setTimeout(r, 0));
    expect(said.mock.calls.length).toBe(before);
  });
});
