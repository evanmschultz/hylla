// @vitest-environment jsdom

import {
  act,
  cleanup,
  render,
  renderHook,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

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

// The model call is the boundary: stubbed so that a broken gate fails fast on
// the assertions below, instead of reaching a real model and leaking into the
// next test.
const model = vi.hoisted(() => ({
  generateText: vi.fn(async () => ({ text: "feat: stub" })),
}));
vi.mock("ai", async (importOriginal) => ({
  ...(await importOriginal<typeof import("ai")>()),
  generateText: model.generateText,
}));

import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import { useChatStore } from "@/modules/ai/store/chatStore";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { SourceControlPanel } from "./SourceControlPanel";
import type { SourceControlSummary } from "./useSourceControl";
import { useSourceControlPanel } from "./useSourceControlPanel";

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

// A local model, which needs no key, chosen and set up: the only thing left
// that can stop the generator is the chat's own off switch.
beforeEach(() => {
  useChatStore.setState({
    selectedModelId: "ollama-local",
    agentMeta: { ...useChatStore.getState().agentMeta, status: "idle" },
  });
  usePreferencesStore.setState({
    ollamaBaseURL: "http://127.0.0.1:11434",
    ollamaModelId: "llama3",
  });
});

afterEach(() => {
  cleanup();
  sent.length = 0;
  model.generateText.mockClear();
});

describe("the AI commit message generator", () => {
  it("cannot run, with a staged change and a ready model", async () => {
    expect(AI_CHAT_ON_THIS_BUILD).toBe(false);
    const { result } = renderHook(() =>
      useSourceControlPanel(true, summary, null),
    );
    // Control: the panel saw the repo and the staged change.
    expect(result.current.stagedEntries).toHaveLength(1);
    expect(result.current.generateCommitMessageHint).toBe(
      "Generate commit message",
    );

    expect(result.current.canGenerateCommitMessage).toBe(false);
    await act(() => result.current.generateCommitMessage());
    expect(sent).not.toContain("git_diff");
    expect(model.generateText).not.toHaveBeenCalled();
    expect(result.current.actionBusy).toBeNull();
  });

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
