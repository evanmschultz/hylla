import type { DesktopSessionInfo } from "@/modules/sidebar/lib/desktopSession";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { describe, expect, it } from "vitest";
import { goneWords, keptLeafFor, keptNoticeOf, keptTabsOf } from "./keptTabs";
import type { EndedNotice } from "./reattach";

/** A desktop tab of two panes, each restored with the shell it names. */
const desktopTab = {
  id: 3,
  kind: "terminal",
  spaceId: "s",
  title: "zsh",
  cwd: "/Users/evan/workspace",
  activeLeafId: 30,
  paneTree: {
    kind: "split",
    id: 1,
    direction: "row",
    sizes: [50, 50],
    children: [
      { kind: "leaf", id: 30, pty: 7 },
      { kind: "leaf", id: 31, pty: 8 },
    ],
  },
} as unknown as Tab;

/** A phone's tab mirroring a desktop terminal: never one the desktop keeps. */
const mirror = {
  id: 4,
  kind: "terminal",
  spaceId: "s",
  title: "x",
  activeLeafId: 40,
  paneTree: { kind: "leaf", id: 40, pty: 9 },
  remote: { connection: {}, sessionId: 9, shellPid: 1 },
} as unknown as Tab;

const ended = (why: "restart" | "stopped"): EndedNotice => ({
  kind: "ended",
  why,
});

describe("the tabs the desktop keeps", () => {
  // DL-661: the desktop hands every paired phone each tab whose shell ended
  // with nobody closing it, by the name its own tab strip shows.
  it("are the panes whose shell is gone, by the tab's own name and the reason", () => {
    const notices = new Map<number, EndedNotice>([
      [30, ended("stopped")],
      [40, ended("restart")],
    ]);
    expect(
      keptTabsOf([desktopTab, mirror], (leaf) => notices.get(leaf) ?? null),
    ).toEqual([{ id: 7, name: "workspace", why: "stopped" }]);
  });

  it("say a failed read as such, so the phone says it too", () => {
    expect(
      keptTabsOf([desktopTab], (leaf) =>
        leaf === 31 ? { kind: "unread", error: "refused" } : null,
      ),
    ).toEqual([{ id: 8, name: "workspace", why: "unread" }]);
  });

  // A phone's "Start a new shell" names the kept terminal; the new shell goes
  // into the pane that kept it, and into no pane whose shell is still live.
  it("take a shell started in their place into the pane that kept it", () => {
    const notices = new Map<number, EndedNotice>([[31, ended("restart")]]);
    const noticeOf = (leaf: number) => notices.get(leaf) ?? null;
    expect([
      keptLeafFor([desktopTab], 8, noticeOf),
      keptLeafFor([desktopTab], 7, noticeOf),
      keptLeafFor([desktopTab], 99, noticeOf),
    ]).toEqual([31, null, null]);
  });
});

describe("a kept tab on the phone", () => {
  const listed = (kept: unknown): DesktopSessionInfo =>
    ({ id: 7, cols: 0, rows: 0, shell_pid: 0, kept }) as DesktopSessionInfo;

  it("says what the desktop's tab says", () => {
    expect([
      keptNoticeOf(listed({ name: "w", why: "stopped" })),
      keptNoticeOf(listed({ name: "w", why: "restart" })),
      keptNoticeOf(listed({ name: "w", why: "unread" }))?.kind,
      keptNoticeOf({ id: 7, cols: 80, rows: 24, shell_pid: 70 }),
    ]).toEqual([ended("stopped"), ended("restart"), "unread", null]);
  });

  // DL-660: "Closed" is said only of a terminal a person closed. A tab whose
  // terminal left the computer's list for any reason the phone cannot know
  // is said to be gone, never closed.
  it("leaves no tab with words claiming someone closed it", () => {
    expect(goneWords("workspace")).toBe(
      "“workspace” is no longer on your computer.",
    );
  });
});
