// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

/** Every command the page sent the desktop, by name. */
const sent = vi.hoisted(() => [] as string[]);

// The desktop at Tauri's IPC, answering before any module loads: a repo with
// a diff to read. Every Hylla module runs as shipped.
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC(
    (cmd) => {
      sent.push(cmd);
      if (cmd === "git_diff") return { diffText: "diff", truncated: false };
      return null;
    },
    { shouldMockEvents: true },
  );
});

import { SourceControlPanel } from "./SourceControlPanel";
import type { SourceControlSummary } from "./useSourceControl";

const repo = {
  repoRoot: "/r",
  branch: "main",
  upstream: null,
  isDetached: false,
};

const summary: SourceControlSummary = {
  workspace: { env: { kind: "local" }, key: "local" } as never,
  repo,
  status: {
    ...repo,
    ahead: 0,
    behind: 0,
    truncated: false,
    changedFiles: [
      {
        path: "a.ts",
        originalPath: null,
        indexStatus: "M",
        worktreeStatus: " ",
        staged: true,
        unstaged: false,
        untracked: false,
        statusLabel: "Modified",
      },
    ],
  },
  changedCount: 1,
  upstream: null,
  ahead: 0,
  behind: 0,
  hasRepo: true,
  isLoading: false,
  localError: null,
  busyAction: null,
  lastRemoteError: null,
  applyStatus: () => {},
  refresh: async () => {},
  runRemoteAction: async () => ({}) as never,
};

afterEach(() => {
  cleanup();
  sent.length = 0;
});

describe("the AI commit message generator", () => {
  it("has no button in the commit box", () => {
    render(
      <SourceControlPanel
        open
        sourceControl={summary}
        onOpenGitGraph={() => {}}
        onOpenDiff={() => {}}
        onOpenFile={() => {}}
        onNavigateToPath={() => {}}
      />,
    );
    // Control: the commit box rendered, with the staged change counted.
    expect(screen.getByRole("textbox")).toBeTruthy();
    expect(
      screen.queryByRole("button", { name: /generate commit message/i }),
    ).toBeNull();
  });
});

describe("the commit box", () => {
  function commitBox() {
    render(
      <SourceControlPanel
        open
        sourceControl={summary}
        onOpenGitGraph={() => {}}
        onOpenDiff={() => {}}
        onOpenFile={() => {}}
        onNavigateToPath={() => {}}
      />,
    );
    const box = screen.getByRole("textbox") as HTMLTextAreaElement;
    return { box, frame: box.parentElement as HTMLElement };
  }

  it("is a text box saying what to type and how to commit, with no button", () => {
    const { box, frame } = commitBox();
    expect(box.placeholder).toBe("Commit message");
    expect(frame.textContent).toContain("to commit");
    expect(frame.querySelectorAll("button")).toHaveLength(0);
  });

  it("passes Mod+G on and asks nothing of git", () => {
    const { box } = commitBox();
    fireEvent.change(box, { target: { value: "feat: x" } });
    const passedOn = fireEvent.keyDown(box, { key: "g", ctrlKey: true });
    const passedOnMac = fireEvent.keyDown(box, { key: "g", metaKey: true });
    expect([passedOn, passedOnMac]).toEqual([true, true]);
    expect(sent).not.toContain("git_diff");
  });

  it("commits on Mod+Enter once a message is typed", async () => {
    const { box } = commitBox();
    expect(fireEvent.keyDown(box, { key: "Enter", ctrlKey: true })).toBe(true);
    expect(sent).not.toContain("git_commit");
    fireEvent.change(box, { target: { value: "feat: x" } });
    expect(fireEvent.keyDown(box, { key: "Enter", ctrlKey: true })).toBe(false);
    await waitFor(() => expect(sent).toContain("git_commit"));
  });
});
