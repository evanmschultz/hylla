// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
} from "@testing-library/react";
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

  // DL-686 item 2: the close line goes when the person next moves. On the
  // phone a move is a tap or a keystroke anywhere, as well as another tab.
  it("takes the close line down at the person's next tap, and at their next keystroke", async () => {
    const link = await import("@/lib/remote/linkStatus");
    const { useTerminalOnScreen } = await import("./terminalOnScreen");
    const { rerender } = renderHook(
      ({ tab }) => useTerminalOnScreen(tab.id, tab),
      { initialProps: { tab: terminalTab(1, "workspace · zsh 1") } },
    );
    const moves: [string, () => void][] = [
      ["tap", () => fireEvent.pointerDown(document.body)],
      ["key", () => fireEvent.keyDown(document.body, { key: "a" })],
    ];
    const seen: [string, readonly string[], readonly string[]][] = [];
    let on = 1;
    for (const [how, move] of moves) {
      link.sayTerminalInfo(`closed:${on}`, `Closed “zsh ${on}”.`, on, true);
      on += 1;
      rerender({ tab: terminalTab(on, `zsh ${on}`) });
      const landed = link.linkInfos();
      move();
      seen.push([how, landed, link.linkInfos()]);
    }

    expect(seen).toEqual([
      ["tap", ["Closed “zsh 1”. Now on “zsh 2”."], []],
      ["key", ["Closed “zsh 2”. Now on “zsh 3”."], []],
    ]);
  });

  /**
   * The phone opens on a terminal before the computer has said its name. A
   * number is a name the computer does not use (proof p01: "Terminal 1" over
   * the computer's "workspace · zsh 1"), so the screen names nothing until
   * the computer has, then names it as the computer does.
   */
  it("names the terminal only by the computer's name, never a number first", async () => {
    const { useTerminalOnScreen } = await import("./terminalOnScreen");
    const { useTerminalNames } = await import(
      "@/modules/terminal/lib/terminalNames"
    );
    const mirror = {
      ...terminalTab(1, "Terminal 3"),
      title: "Terminal 3",
      remote: { sessionId: 3 },
    } as TerminalTab;
    const { result } = renderHook(() => useTerminalOnScreen(1, mirror));
    const first = result.current;
    act(() =>
      useTerminalNames.setState({
        names: new Map([[3, "workspace · zsh 3"]]),
      }),
    );

    expect([first, result.current]).toEqual([null, "workspace · zsh 3"]);
  });

  /**
   * New in the phone's own drawer makes the tab before the computer has
   * started its shell. The tab's stand-in title ("shell") is no name the
   * computer gives, so the screen says nothing until the shell has a number
   * and the computer has named it, then its name: one name, never two
   * (DL-685 item 3, item 4).
   */
  it("names a terminal New just started only by the computer's name, never by the tab's stand-in", async () => {
    let pty: number | null = null;
    const heard = new Set<() => void>();
    vi.doMock("@/modules/terminal/lib/useTerminalSession", () => ({
      desktopPtyForLeaf: () => pty,
      subscribeAnyPtyId: (cb: () => void) => {
        heard.add(cb);
        return () => heard.delete(cb);
      },
    }));
    const { useTerminalOnScreen } = await import("./terminalOnScreen");
    const { useTerminalNames } = await import(
      "@/modules/terminal/lib/terminalNames"
    );
    const started = { ...terminalTab(7), title: "shell" } as TerminalTab;
    const { result } = renderHook(() => useTerminalOnScreen(7, started));
    const seen: (string | null)[] = [result.current];
    act(() => {
      pty = 4;
      for (const cb of heard) cb();
    });
    seen.push(result.current);
    act(() => useTerminalNames.setState({ names: new Map([[4, NAME]]) }));
    seen.push(result.current);
    vi.doUnmock("@/modules/terminal/lib/useTerminalSession");

    expect(seen).toEqual([null, null, NAME]);
  });

  it("holds the title's place while the name is not known, and says why", async () => {
    const { PhoneTerminalName } = await import("./terminalOnScreen");
    render(<PhoneTerminalName name={null} />);

    const title = screen.getByRole("heading", { level: 1 });
    expect([
      title.getAttribute("aria-busy"),
      title.textContent,
      /Terminal \d/.test(title.textContent ?? ""),
    ]).toEqual(["true", "Reading the terminal's name", false]);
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
});
