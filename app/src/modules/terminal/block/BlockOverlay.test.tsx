// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const chat = vi.hoisted(() => ({ attachSelection: vi.fn() }));

vi.mock("@tauri-apps/api/path", () => ({ homeDir: async () => "/home/u" }));
vi.mock("@/modules/ai/store/chatStore", () => ({
  useChatStore: { getState: () => chat },
}));

import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import { BlockOverlay } from "./BlockOverlay";
import type { PositionedBlock } from "./lib/blockDecorations";

const finished: PositionedBlock = {
  id: "b1",
  command: "echo hi",
  cwd: "/home/u",
  exitCode: 0,
  running: false,
  ok: true,
  startedAt: 1_000,
  finishedAt: 2_000,
  top: 0,
  bottom: 40,
  headerTop: 0,
};

afterEach(() => {
  cleanup();
  chat.attachSelection.mockClear();
});

describe("a finished block's menu", () => {
  it("offers no way to send the block to the AI chat", async () => {
    expect(AI_CHAT_ON_THIS_BUILD).toBe(false);
    render(
      <BlockOverlay
        subscribe={() => () => {}}
        getVisible={() => ({ blocks: [finished], sticky: null })}
        readOutput={() => "hi"}
        searchBlock={() => []}
        revealMatch={() => {}}
        clearSearch={() => {}}
        promptReady
        onRunAgain={() => {}}
        onRestoreFocus={() => {}}
      />,
    );
    fireEvent.keyDown(screen.getByTitle("Block actions"), { key: "Enter" });
    const menu = await screen.findByRole("menu");
    // Control: the menu opened with its other actions.
    expect(menu.textContent).toContain("Copy command and output");
    expect(menu.textContent).toContain("Find in block");
    expect(menu.textContent).not.toMatch(/\bAI\b/);
    expect(chat.attachSelection).not.toHaveBeenCalled();
  });
});
