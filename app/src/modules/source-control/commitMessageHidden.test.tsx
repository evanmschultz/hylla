// @vitest-environment jsdom

import {
  act,
  cleanup,
  render,
  renderHook,
  screen,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const git = vi.hoisted(() => ({
  gitDiff: vi.fn(async () => ({ diffText: "diff", truncated: false })),
}));

// A provider that needs no key and a ready model, so the only thing left that
// can stop the generator is the chat's own off switch.
vi.mock(import("@/modules/ai/config"), async (importOriginal) => ({
  ...(await importOriginal()),
  modelSupportsTemperature: () => true,
  providerNeedsKey: () => false,
  resolveModel: () =>
    ({ id: "gpt-test", provider: "openai" }) as unknown as ReturnType<
      typeof import("@/modules/ai/config").resolveModel
    >,
}));
vi.mock("@/modules/ai/store/chatStore", () => {
  const state = {
    selectedModelId: "gpt-test",
    agentMeta: { status: "idle" },
    apiKeys: {},
  };
  const useChatStore = (sel: (s: typeof state) => unknown) => sel(state);
  useChatStore.getState = () => state;
  return { useChatStore };
});
vi.mock("@/modules/settings/preferences", () => {
  const state = {
    lmstudioModelId: "",
    mlxModelId: "",
    ollamaModelId: "",
    openaiCompatibleBaseURL: "",
    openaiCompatibleModelId: "",
    openrouterModelId: "",
  };
  const usePreferencesStore = (sel: (s: typeof state) => unknown) => sel(state);
  usePreferencesStore.getState = () => state;
  return { usePreferencesStore };
});
vi.mock("@/modules/ai/lib/native", () => ({ native: git }));
// Stubbed so that a broken gate fails fast on the assertions below, instead of
// hanging on a real model call and leaking into the next test.
const model = vi.hoisted(() => ({
  generateText: vi.fn(async () => ({ text: "feat: stub" })),
}));
vi.mock("@/modules/ai/lib/agent", () => ({
  buildConfiguredLanguageModel: async () => ({}),
}));
vi.mock("ai", () => ({ generateText: model.generateText }));

import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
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

afterEach(() => {
  cleanup();
  git.gitDiff.mockClear();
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
    expect(git.gitDiff).not.toHaveBeenCalled();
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
