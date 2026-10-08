// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { DesktopIpc } from "../terminalBoundary.test-support";

// The desktop answers the path plugin's home lookup as the overlay loads.
const ipc = new DesktopIpc().install();
ipc.answer = (cmd) => {
  if (cmd === "plugin:path|resolve_directory") return "/home/u";
  throw new Error(`unexpected ${cmd}`);
};

const { AI_CHAT_ON_THIS_BUILD } = await import("@/modules/ai/lib/availability");
const { useChatStore } = await import("@/modules/ai/store/chatStore");
const { BlockOverlay } = await import("./BlockOverlay");
type PositionedBlock = import("./lib/blockDecorations").PositionedBlock;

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
    // Nothing reached the chat, whatever the menu did.
    expect(useChatStore.getState().pendingSelections).toEqual([]);
  });
});
