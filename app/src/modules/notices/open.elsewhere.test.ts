// @vitest-environment jsdom

/**
 * A bell notice another page kept names its terminal by the desktop's
 * terminal number, which never repeats; its tab numbers are that page's. On
 * the desktop it opens the pane holding that terminal here, or says plainly
 * the terminal is gone and leaves the person where they were.
 */

import type { Tab } from "@/modules/tabs";
import { beforeEach, describe, expect, it, vi } from "vitest";

// The terminal code listens for the desktop's events as it loads; nothing
// here asks the desktop anything.
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC(
    (cmd) => {
      throw new Error(`the opener asked for ${cmd}`);
    },
    { shouldMockEvents: true },
  );
});

const toast = vi.hoisted(() => Object.assign(vi.fn(), { error: vi.fn() }));
vi.mock("sonner", () => ({ toast }));

import {
  NOTICE_FROM_EARLIER,
  openNoticeOnPhone,
  openNoticeTerminal,
  STAYED,
  TERMINAL_GONE,
} from "./open";

const tab = (id: number, tree: unknown, extra = {}) =>
  ({
    id,
    kind: "terminal",
    title: `t${id}`,
    paneTree: tree,
    activeLeafId: 100 + id,
    ...extra,
  }) as unknown as Tab;

beforeEach(() => {
  toast.error.mockClear();
});

describe("a notice another page kept, opened on the desktop", () => {
  it("goes to a restored pane still holding that terminal", () => {
    const tabs = [
      tab(1, { kind: "leaf", id: 11, pty: 40 }),
      tab(2, {
        kind: "split",
        id: 20,
        dir: "row",
        children: [
          { kind: "leaf", id: 21 },
          { kind: "leaf", id: 22, pty: 41 },
        ],
      }),
    ];
    const go = vi.fn();

    openNoticeTerminal(tabs, 41, go);

    expect(go).toHaveBeenCalledWith(2, 22);
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("goes to a tab mirroring that terminal", () => {
    const tabs = [
      tab(3, { kind: "leaf", id: 31 }, { remote: { sessionId: 41 } }),
    ];
    const go = vi.fn();

    openNoticeTerminal(tabs, 41, go);

    expect(go).toHaveBeenCalledWith(3, 103);
  });

  it("says the terminal is gone when no pane holds it, and stays put", () => {
    const go = vi.fn();

    openNoticeTerminal([tab(1, { kind: "leaf", id: 11, pty: 40 })], 41, go);

    expect(go).not.toHaveBeenCalled();
    expect(toast.error).toHaveBeenCalledWith(TERMINAL_GONE, {
      description: STAYED,
    });
  });

  it("on the phone, opens the desktop terminal with the shell it ran, or says it cannot", () => {
    const open = vi.fn(async () => {});

    openNoticeOnPhone(41, 9001, open);
    expect(open).toHaveBeenCalledWith(41, 9001);

    open.mockClear();
    openNoticeOnPhone(41, null, open);
    openNoticeOnPhone(null, null, open);
    expect(open).not.toHaveBeenCalled();
    expect(toast.error.mock.calls).toEqual([
      [TERMINAL_GONE, { description: STAYED }],
      [NOTICE_FROM_EARLIER, { description: STAYED }],
    ]);
  });

  it("says a notice naming no terminal number cannot open anything", () => {
    const go = vi.fn();

    openNoticeTerminal([tab(1, { kind: "leaf", id: 0 })], null, go);

    expect(go).not.toHaveBeenCalled();
    expect(toast.error).toHaveBeenCalledWith(NOTICE_FROM_EARLIER, {
      description: STAYED,
    });
  });
});
