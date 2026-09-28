// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

const open = vi.hoisted(() => ({
  openQuestion: vi.fn(async () => true),
  loadNoticeBoard: vi.fn(),
}));
vi.mock("@/modules/notices/open", () => open);

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => false),
}));

import { useAgentStore } from "../store/agentStore";
import { NotificationBell } from "./NotificationBell";

beforeAll(() => {
  // jsdom ships no ResizeObserver; the popover measures its anchor.
  (globalThis as Record<string, unknown>).ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(() => {
  cleanup();
  open.openQuestion.mockClear();
  useAgentStore.setState({ notifications: [] });
});

const Q = "hylla.work@main/question/q1";

function openBell(onActivate = vi.fn()) {
  render(
    <NotificationBell onActivate={onActivate} onActivateLocal={vi.fn()} />,
  );
  fireEvent.click(screen.getByTitle("Agent notifications"));
  return onActivate;
}

describe("a bell row", () => {
  it("for a board question opens that question, never a terminal", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "orchestrator",
      kind: "question",
      tabId: 0,
      leafId: 0,
      title: "Which lane?",
      questionId: Q,
    });
    const onActivate = openBell();

    fireEvent.click(await screen.findByText("Which lane?"));

    expect(open.openQuestion).toHaveBeenCalledTimes(1);
    expect(open.openQuestion).toHaveBeenCalledWith(Q, open.loadNoticeBoard);
    expect(onActivate).not.toHaveBeenCalled();
  });

  it("for a terminal goes to that terminal", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 4,
      leafId: 5,
      title: "cargo",
    });
    const onActivate = openBell();

    fireEvent.click(await screen.findByText("cargo"));

    expect(onActivate).toHaveBeenCalledWith(4, 5);
    expect(open.openQuestion).not.toHaveBeenCalled();
  });
});
