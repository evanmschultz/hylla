// @vitest-environment jsdom

import { act, cleanup, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopMirror,
  type IpcAnswer,
  installTerminalHost,
  layOutCells,
  renderPane,
} from "./terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("./terminalBoundary.test-support"));

/** Who the desktop says has each terminal now; none until a test says. */
let owner: unknown = null;
/** The desktop, across IPC: it names itself and who has the terminal. */
const desktop: IpcAnswer = (cmd) => {
  if (cmd === "desktop_name") return "Evans-MacBook-Pro";
  if (cmd === "terminal_owner") return owner;
  return null;
};
const ipc = new DesktopIpc().install();
ipc.reset(desktop);
installTerminalHost();
layOutCells({ width: 8, height: 20 });

const { setLinkStatus } = await import("@/lib/remote/linkStatus");
const { NOT_LIVE_AFTER_MS } = await import("./MirrorNotLive");
const { TERMINAL_OWNER_EVENT } = await import("./lib/terminalOwner");
const session = await import("./lib/useTerminalSession");

const PTY = 7;

/** The desktop saying another device has the terminal: who has control is drawn. */
function heldBy(pty: number) {
  owner = {
    pty,
    holder: null,
    holdMs: 400,
    owner: { device: "this Mac", connection: 3 },
  };
  act(() => {
    ipc.emit(TERMINAL_OWNER_EVENT, owner);
  });
}
const ownerMark = (pane: HTMLElement) =>
  pane.querySelector('[data-testid="terminal-owner-blur"]');

afterEach(async () => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllEnvs();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
  owner = null;
  ipc.reset(desktop);
  setLinkStatus("live");
});

const PROMPT = new TextEncoder().encode("$ ");

/** Time passing with no stream, under fake timers. */
const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });

/**
 * The cover's own tests render the cover. These render the PANE, which is
 * what puts the cover over a terminal: with the pane's use of it gone, every
 * one of the cover's tests still passes and a stale screen reads as live.
 */
describe("TerminalPane says when its screen is not the terminal now", () => {
  it("covers a mirrored pane whose stream is away, inside the pane, over its grid", async () => {
    setLinkStatus("live");
    const mirror = new DesktopMirror(ipc, desktop);
    const connection = await mirror.connection();
    const { container } = await renderPane({
      leafId: 1,
      remote: { connection, sessionId: PTY },
    });
    await waitFor(() => expect(connection.streaming).toBe(true));
    // Its first screen: an answered view with nothing drawn is on its way,
    // and stays so until the grid has drawn it, never a blank frame between.
    act(() => mirror.send({ kind: "output", data: PROMPT }));
    const pane = container.firstElementChild as HTMLElement;
    const grid = pane.querySelector("[data-mirror-scroll]");
    expect(grid).not.toBeNull();
    expect(
      pane
        .querySelector('[data-testid="mirror-not-live"]')
        ?.getAttribute("data-connecting"),
    ).toBe("true");
    await waitFor(() =>
      expect(pane.querySelector('[data-testid="mirror-not-live"]')).toBeNull(),
    );
    heldBy(PTY);
    await waitFor(() => expect(ownerMark(pane)).not.toBeNull());

    vi.useFakeTimers();
    act(() => setLinkStatus("lost"));
    await pass(NOT_LIVE_AFTER_MS + 1);

    const cover = pane.querySelector<HTMLElement>(
      '[data-testid="mirror-not-live"]',
    );
    expect(cover).not.toBeNull();
    expect(cover?.textContent).toContain("Not live.");
    // Over the grid, as a sibling after it and filling the pane; never inside
    // the scroller, where it would scroll away with the text.
    expect(cover?.parentElement).toBe(pane);
    expect(grid?.contains(cover as Node)).toBe(false);
    expect(cover?.className).toMatch(/\babsolute\b/);
    expect(cover?.className).toMatch(/\binset-x-0\b/);
    expect(cover?.className).toMatch(/\bbottom-0\b/);
    // From the pane's top, where nothing stands over the view.
    expect(cover?.style.top).toBe("var(--terminal-cover-top, 0px)");
    expect(pane.style.getPropertyValue("--terminal-cover-top")).toBe("");
    // Who has control is not said of a screen that is not the terminal now.
    expect(ownerMark(pane)).toBeNull();

    // The link back, and the attach over it answered: no wait.
    await act(async () => {
      setLinkStatus("live");
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(pane.querySelector('[data-testid="mirror-not-live"]')).toBeNull();
    expect(ownerMark(pane)).not.toBeNull();
  }, 60_000);

  // No phone owns a terminal (DL-656): in the phone build every pane mirrors
  // a desktop terminal, so every pane there is covered while the link is away.
  it("covers a pane in the phone build while the link is away", async () => {
    vi.stubEnv("MODE", "mobile");
    setLinkStatus("live");
    const mirror = new DesktopMirror(ipc, desktop);
    const connection = await mirror.connection();
    const { container } = await renderPane({
      leafId: 2,
      remote: { connection, sessionId: PTY },
    });
    await waitFor(() => expect(connection.streaming).toBe(true));
    act(() => mirror.send({ kind: "output", data: PROMPT }));
    const pane = container.firstElementChild as HTMLElement;
    // Once the grid has drawn the first screen.
    await waitFor(() =>
      expect(pane.querySelector('[data-testid="mirror-not-live"]')).toBeNull(),
    );

    vi.useFakeTimers();
    act(() => setLinkStatus("lost"));
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(
      pane.querySelector('[data-testid="mirror-not-live"]'),
    ).not.toBeNull();

    // The link back, and the attach over it answered.
    await act(async () => {
      setLinkStatus("live");
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(pane.querySelector('[data-testid="mirror-not-live"]')).toBeNull();
  });

  // A desktop window has no link to lose: nothing here ever covers it.
  it("never covers the desktop's own terminal", async () => {
    ipc.reset((cmd, args) => (cmd === "pty_open" ? 41 : desktop(cmd, args)));
    const { container } = await renderPane({ leafId: 3 });
    await waitFor(() => expect(session.ptyIdForLeaf(3)).toBe(41));
    vi.useFakeTimers();
    act(() => setLinkStatus("lost"));
    await pass(NOT_LIVE_AFTER_MS * 2);
    expect(
      container.querySelector('[data-testid="mirror-not-live"]'),
    ).toBeNull();
  });
});
