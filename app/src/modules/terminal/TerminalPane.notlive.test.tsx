// @vitest-environment jsdom

import type { RemoteConnection } from "@/lib/remote/connection";
import { setLinkStatus } from "@/lib/remote/linkStatus";
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RemoteTarget } from "./lib/remote-bridge";

const world = vi.hoisted(() => ({ phone: false }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) =>
    cmd === "desktop_name" ? "Evans-MacBook-Pro" : null,
}));
vi.mock("@/modules/theme", () => ({
  useTheme: () => ({
    resolvedMode: "light",
    effectiveThemeId: "t",
    customThemes: [],
  }),
}));
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => world.phone,
}));
vi.mock("./block/BlockOverlay", () => ({ BlockOverlay: () => null }));
vi.mock("./block/BlockWatermark", () => ({ BlockWatermark: () => null }));
// Who has control, as a mark the test can find: drawn only over a live screen.
vi.mock("./TerminalOwnerCursor", () => ({
  LeafOwnerCursor: () => <span data-testid="owner-mark" />,
  TerminalOwnerCursor: () => <span data-testid="owner-mark" />,
}));
vi.mock("./lib/mirrorFit", () => ({
  ROW_CUT_VAR: "--mirror-row-cut",
  HELD_GRID_HEIGHT: "max(100%, var(--phone-rest-height, 0px))",
  useMirrorFit: () => {},
  drawnRowHeight: () => 20,
}));
vi.mock("./lib/rendererPool", () => ({
  getLiveSlotForLeaf: () => null,
}));
vi.mock("./lib/useTerminalSession", () => ({
  leafReplayCut: () => false,
  subscribeReplayCut: () => () => {},
  focusLeafInput: () => {},
  submitToLeaf: () => {},
  useTerminalSession: () => ({
    applyTheme: () => {},
    write: () => {},
    focus: () => {},
    getBuffer: () => null,
    getSelection: () => null,
    blockMode: "raw",
  }),
}));

/** A mirrored view whose stream the test turns on and off. */
function view() {
  let streaming = true;
  const heard = new Set<(s: boolean) => void>();
  const connection = {
    state: "attached",
    get streaming() {
      return streaming;
    },
    onStreaming(fn: (s: boolean) => void) {
      heard.add(fn);
      return () => heard.delete(fn);
    },
    on: () => () => {},
  } as unknown as RemoteConnection;
  return {
    target: { sessionId: 7, connection } as unknown as RemoteTarget,
    stream(next: boolean) {
      streaming = next;
      for (const fn of heard) fn(next);
    },
  };
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  world.phone = false;
  setLinkStatus("live");
});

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
    const { TerminalPane } = await import("./TerminalPane");
    const { NOT_LIVE_AFTER_MS } = await import("./MirrorNotLive");
    const v = view();
    const { container } = render(
      <TerminalPane leafId={1} visible remote={v.target} />,
    );
    const pane = container.firstElementChild as HTMLElement;
    const grid = pane.querySelector("[data-mirror-scroll]");
    expect(grid).not.toBeNull();
    expect(pane.querySelector('[data-testid="mirror-not-live"]')).toBeNull();
    expect(pane.querySelector('[data-testid="owner-mark"]')).not.toBeNull();

    act(() => v.stream(false));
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
    expect(pane.querySelector('[data-testid="owner-mark"]')).toBeNull();

    act(() => v.stream(true));
    expect(pane.querySelector('[data-testid="mirror-not-live"]')).toBeNull();
    expect(pane.querySelector('[data-testid="owner-mark"]')).not.toBeNull();
  }, 60_000);

  it("covers the phone's own terminal while the link is away", async () => {
    world.phone = true;
    const { TerminalPane } = await import("./TerminalPane");
    const { NOT_LIVE_AFTER_MS } = await import("./MirrorNotLive");
    setLinkStatus("live");
    const { container } = render(<TerminalPane leafId={2} visible />);
    const pane = container.firstElementChild as HTMLElement;
    expect(pane.querySelector('[data-testid="mirror-not-live"]')).toBeNull();

    act(() => setLinkStatus("lost"));
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(
      pane.querySelector('[data-testid="mirror-not-live"]'),
    ).not.toBeNull();

    act(() => setLinkStatus("live"));
    expect(pane.querySelector('[data-testid="mirror-not-live"]')).toBeNull();
  });

  // A desktop window has no link to lose: nothing here ever covers it.
  it("never covers the desktop's own terminal", async () => {
    const { TerminalPane } = await import("./TerminalPane");
    const { NOT_LIVE_AFTER_MS } = await import("./MirrorNotLive");
    const { container } = render(<TerminalPane leafId={3} visible />);
    act(() => setLinkStatus("lost"));
    await pass(NOT_LIVE_AFTER_MS * 2);
    expect(
      container.querySelector('[data-testid="mirror-not-live"]'),
    ).toBeNull();
  });
});
