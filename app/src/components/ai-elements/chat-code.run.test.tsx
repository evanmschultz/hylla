// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs";
import { useActiveTerminalWriter } from "@/modules/terminal/lib/activeTerminal";
import type { TerminalPaneHandle } from "@/modules/terminal/TerminalPane";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { type RefObject, useRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MarkdownCode } from "./markdown-code";

/**
 * Run on a shell code block in a card's text types the block into the active
 * tab's terminal and focuses it. These tests hold what reaches that terminal.
 */

type Props = {
  activeId: number;
  tabs: Tab[];
  terminalRefs: RefObject<Map<number, TerminalPaneHandle>>;
};

// What the app mounts so a code block can reach the active terminal.
function ActiveTerminal({ activeId, tabs, terminalRefs }: Props) {
  useActiveTerminalWriter(activeId, tabs, terminalRefs);
  return null;
}

function terminal(id: number, leaf: number, extra: Partial<Tab> = {}): Tab {
  return {
    id,
    kind: "terminal",
    spaceId: "s",
    title: "zsh",
    paneTree: { kind: "leaf", id: leaf },
    activeLeafId: leaf,
    ...extra,
  } as Tab;
}

const editor = { id: 3, kind: "editor", spaceId: "s", path: "/a.ts" } as Tab;

function handle() {
  return {
    write: vi.fn(),
    focus: vi.fn(),
    getBuffer: () => null,
    getSelection: () => null,
  } satisfies TerminalPaneHandle;
}

function Page({
  activeId,
  tabs,
  handles,
  code = "ls -la\n",
  lang = "bash",
}: {
  activeId: number;
  tabs: Tab[];
  handles: Map<number, TerminalPaneHandle>;
  code?: string;
  lang?: string;
}) {
  const terminalRefs = useRef(handles);
  return (
    <>
      <ActiveTerminal
        activeId={activeId}
        tabs={tabs}
        terminalRefs={terminalRefs}
      />
      <MarkdownCode className={`language-${lang}`}>{code}</MarkdownCode>
    </>
  );
}

function run(): HTMLElement {
  return screen.getByRole("button", { name: "Run in active terminal" });
}

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("Run on a shell code block", () => {
  it("types the block into the active tab's terminal, focuses it, and says Sent", () => {
    vi.useFakeTimers();
    const active = handle();
    const other = handle();
    render(
      <Page
        activeId={1}
        tabs={[terminal(1, 10), terminal(2, 20)]}
        handles={
          new Map([
            [10, active],
            [20, other],
          ])
        }
      />,
    );
    expect(run().textContent).toBe("Run");

    fireEvent.click(run());

    expect(active.write).toHaveBeenCalledExactlyOnceWith("ls -la");
    expect(active.focus).toHaveBeenCalledOnce();
    expect(other.write).not.toHaveBeenCalled();
    expect(run().textContent).toBe("Sent");

    act(() => {
      vi.advanceTimersByTime(1500);
    });
    expect(run().textContent).toBe("Run");
  });

  it("types every line as written, with no Enter added", () => {
    const active = handle();
    render(
      <Page
        activeId={1}
        tabs={[terminal(1, 10)]}
        handles={new Map([[10, active]])}
        code={"cd app\npnpm test\n"}
        lang="zsh"
      />,
    );
    fireEvent.click(run());
    expect(active.write).toHaveBeenCalledExactlyOnceWith("cd app\npnpm test");
  });

  it("types into a private terminal too", () => {
    const active = handle();
    render(
      <Page
        activeId={1}
        tabs={[terminal(1, 10, { private: true } as Partial<Tab>)]}
        handles={new Map([[10, active]])}
      />,
    );
    fireEvent.click(run());
    expect(active.write).toHaveBeenCalledExactlyOnceWith("ls -la");
  });

  it("follows the tab that is active when it is pressed", () => {
    const first = handle();
    const second = handle();
    const tabs = [terminal(1, 10), terminal(2, 20)];
    const handles = new Map([
      [10, first],
      [20, second],
    ]);
    const { rerender } = render(
      <Page activeId={1} tabs={tabs} handles={handles} />,
    );
    rerender(<Page activeId={2} tabs={tabs} handles={handles} />);
    fireEvent.click(run());
    expect(first.write).not.toHaveBeenCalled();
    expect(second.write).toHaveBeenCalledExactlyOnceWith("ls -la");
  });

  it("does nothing, and still says Run, when the active tab is not a terminal", () => {
    const term = handle();
    render(
      <Page
        activeId={3}
        tabs={[terminal(1, 10), editor]}
        handles={new Map([[10, term]])}
      />,
    );
    fireEvent.click(run());
    expect(term.write).not.toHaveBeenCalled();
    expect(term.focus).not.toHaveBeenCalled();
    expect(run().textContent).toBe("Run");
  });

  it("does nothing when the active terminal has no pane yet", () => {
    const term = handle();
    render(
      <Page
        activeId={1}
        tabs={[terminal(1, 10)]}
        handles={new Map([[20, term]])}
      />,
    );
    fireEvent.click(run());
    expect(term.write).not.toHaveBeenCalled();
    expect(run().textContent).toBe("Run");
  });

  it("has no Run on a block that is not shell", () => {
    render(
      <Page
        activeId={1}
        tabs={[terminal(1, 10)]}
        handles={new Map([[10, handle()]])}
        code={"const a = 1;\n"}
        lang="ts"
      />,
    );
    expect(
      screen.queryByRole("button", { name: "Run in active terminal" }),
    ).toBeNull();
  });
});
