// @vitest-environment jsdom

import { cleanup, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => null),
  transformCallback: vi.fn(() => 1),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

import type { TerminalTab } from "@/modules/tabs/lib/useTabs";

const NAME = "workspace · zsh 4";

function terminalTab(id: number, sessionTitle?: string): TerminalTab {
  return {
    id,
    kind: "terminal",
    title: "zsh",
    spaceId: "default",
    paneTree: { kind: "leaf", id: 100 + id },
    activeLeafId: 100 + id,
    sessionTitle,
  } as TerminalTab;
}

beforeEach(() => {
  vi.resetModules();
  vi.stubEnv("MODE", "mobile");
});

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

describe("the terminal on the phone's screen", () => {
  /**
   * A line about a terminal that closed lands over the tab the person is put
   * on, and names it by the name that screen shows (DL-686 item 2). The name
   * is what the screen says, so it must reach the notices: a build that says
   * only the tab's number names nothing the reader can see.
   */
  it("tells the notices the tab on screen by the name the screen shows", async () => {
    const link = await import("@/lib/remote/linkStatus");
    const { useTerminalOnScreen } = await import("./terminalOnScreen");
    const { result, rerender } = renderHook(
      ({ tab }) => useTerminalOnScreen(tab.id, tab),
      { initialProps: { tab: terminalTab(1, "workspace · zsh 1") } },
    );
    // Terminal 1 closes while on screen: its line sits over the next tab.
    link.sayTerminalNotice("closed:1", "“workspace · zsh 1” closed.", 1, true);

    rerender({ tab: terminalTab(4, NAME) });

    expect([result.current, link.linkNotices()]).toEqual([
      NAME,
      [`“workspace · zsh 1” closed. ${link.landedWords(NAME)}`],
    ]);
    link.clearLinkNotices();
  });

  it("names the terminal at the top of the phone's screen", async () => {
    const { PhoneTerminalName } = await import("./terminalOnScreen");
    render(<PhoneTerminalName name={NAME} />);

    const title = screen.getByRole("heading", { level: 1 });
    expect([title.textContent, title.dataset.testid]).toEqual([
      NAME,
      "phone-terminal-name",
    ]);
  });

  it("draws no empty title where no tab is named", async () => {
    const { PhoneTerminalName } = await import("./terminalOnScreen");
    const { container } = render(<PhoneTerminalName name={null} />);

    expect(container.innerHTML).toBe("");
  });
});
