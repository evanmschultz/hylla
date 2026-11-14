// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import type { ComponentProps } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/**
 * The bar under a terminal on a build with no chat: the terminal's chips over
 * its shell input. These tests hold its markup and what it hands the shell.
 */

type ShellProps = {
  leafId: number;
  mode: string;
  focused: boolean;
  themeKey: string;
  onSubmit: (command: string) => void;
  onInterrupt: () => void;
  getCwd: () => string | null;
};

const shell = vi.hoisted(() => ({ last: null as ShellProps | null }));
const block = vi.hoisted(() => ({
  mode: "prompt",
  submitCommand: vi.fn(),
  interrupt: vi.fn(),
  getCwd: vi.fn(() => "/Users/me/code/hylla"),
}));
const branchCalls = vi.hoisted(() => [] as [string | null, number][]);

vi.mock("@/modules/terminal/block/ShellInput", () => ({
  default: (props: ShellProps) => {
    shell.last = props;
    return (
      <button
        type="button"
        data-testid="shell-input"
        data-leaf={props.leafId}
        data-mode={props.mode}
        data-focused={String(props.focused)}
        data-theme-key={props.themeKey}
        onClick={() => props.onSubmit("ls -la")}
        onKeyDown={(e) => {
          if (e.key === "c" && e.ctrlKey) props.onInterrupt();
        }}
      >
        shell
      </button>
    );
  },
}));

vi.mock("@/modules/terminal/lib/blockController", () => ({
  useBlockController: (leafId: number | null) =>
    leafId == null
      ? null
      : {
          blockMode: block.mode,
          submitCommand: block.submitCommand,
          interrupt: block.interrupt,
          getCwd: block.getCwd,
        },
}));

vi.mock("@/modules/theme", () => ({
  useTheme: () => ({
    resolvedMode: "dark",
    themeId: "hylla",
    customThemes: [],
  }),
}));

vi.mock("./useSystemInfo", () => ({
  useSystemInfo: () => ({ os: "macOS", shell: "zsh" }),
}));

vi.mock("./useGitBranch", () => ({
  useGitBranch: (cwd: string | null, nonce = 0) => {
    branchCalls.push([cwd, nonce]);
    return cwd ? "main" : null;
  },
}));

// Icons drawn by name, so the markup below reads.
vi.mock("@hugeicons/react", async () => {
  const icons = await vi.importActual<Record<string, unknown>>(
    "@hugeicons/core-free-icons",
  );
  const names = new Map(Object.entries(icons).map(([k, v]) => [v, k]));
  return {
    HugeiconsIcon: ({
      icon,
      size,
      strokeWidth,
      className,
    }: {
      icon: unknown;
      size?: number;
      strokeWidth?: number;
      className?: string;
    }) => (
      <svg
        data-icon={names.get(icon) ?? "unknown"}
        data-size={size}
        data-stroke={strokeWidth}
        className={className}
      />
    ),
  };
});

const { WorkspaceInputBar } = await import("./WorkspaceInputBar");

type BarProps = ComponentProps<typeof WorkspaceInputBar>;

// What a build with the chat off passes.
const CHAT_OFF = { hasComposer: false, keysLoaded: true, onConnect: () => {} };

function blockTab(over: Partial<BarProps> = {}) {
  return {
    ...CHAT_OFF,
    isBlockTab: true,
    isTerminalTab: true,
    activeLeafId: 7,
    cwd: "/Users/me/code/hylla",
    home: "/Users/me",
    panelOpen: false,
    ...over,
  };
}

function lastBranchCall() {
  return branchCalls[branchCalls.length - 1];
}

function bar(): HTMLElement {
  const el = document.querySelector<HTMLElement>("[data-ai-input-bar]");
  if (!el) throw new Error("no input bar");
  return el;
}

beforeEach(() => {
  shell.last = null;
  block.mode = "prompt";
  block.submitCommand.mockClear();
  block.interrupt.mockClear();
  branchCalls.length = 0;
});

afterEach(() => {
  cleanup();
});

describe("the input bar on a build with no chat", () => {
  it("draws the terminal's chips over its shell input, and no Shell or AI switch", async () => {
    const props = blockTab();
    render(<WorkspaceInputBar {...props} />);
    await screen.findByTestId("shell-input");
    expect(bar().outerHTML).toMatchInlineSnapshot(
      `"<div data-ai-input-bar="true" data-state="open" class="hylla-reveal" aria-hidden="false"><div><div class="shrink-0 border-t border-border/60 bg-card/40 px-3 py-2"><div class="flex flex-col gap-2 rounded-lg px-1 py-1"><div class="flex flex-wrap items-center gap-1.5"><div title="macOS" class="group inline-flex h-[22px] items-center gap-1.5 rounded-md border text-small leading-none px-1.5 animate-in fade-in-0 zoom-in-95 duration-150 pointer-events-none select-none border-border/40 bg-foreground/[0.03] text-foreground/75"><svg data-icon="AppleIcon" data-size="12" data-stroke="2" class="shrink-0"></svg></div><div title="/Users/me/code/hylla" class="group inline-flex h-[22px] items-center gap-1.5 rounded-md border text-small leading-none px-2 animate-in fade-in-0 zoom-in-95 duration-150 pointer-events-none select-none border-border/40 bg-foreground/[0.03] text-foreground/75"><svg data-icon="FolderIcon" data-size="11" data-stroke="1.75" class="shrink-0 text-foreground/60"></svg><span class="max-w-[12rem] truncate">~/code/hylla</span></div><div title="Branch: main" class="group inline-flex h-[22px] items-center gap-1.5 rounded-md border text-small leading-none px-2 animate-in fade-in-0 zoom-in-95 duration-150 pointer-events-none select-none border-border/40 bg-foreground/[0.03] text-foreground/75"><svg data-icon="GitGraph" data-size="11" data-stroke="1.75" class="shrink-0 text-foreground/60"></svg><span class="max-w-[12rem] truncate">main</span></div><div class="group inline-flex h-[22px] items-center gap-1.5 rounded-md border text-small leading-none px-2 animate-in fade-in-0 zoom-in-95 duration-150 pointer-events-none select-none border-border/40 bg-foreground/[0.03] text-foreground/75"><svg data-icon="CommandLineIcon" data-size="11" data-stroke="1.75" class="shrink-0 text-foreground/60"></svg><span class="max-w-[12rem] truncate">zsh</span></div></div><div class="flex items-end gap-2.5"><div class="relative min-w-0 flex-1"><div class=""><button type="button" data-testid="shell-input" data-leaf="7" data-mode="prompt" data-focused="true" data-theme-key="dark:hylla:0">shell</button></div></div></div></div></div></div></div>"`,
    );
    expect(screen.queryByRole("button", { name: "AI" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Shell" })).toBeNull();
  });

  it("shows a folder outside home in full, and only the chips it knows", async () => {
    const props = blockTab({ cwd: "/opt/work", home: null });
    render(<WorkspaceInputBar {...props} />);
    await screen.findByTestId("shell-input");
    const chips = bar().querySelector(".flex.flex-wrap");
    expect(chips?.textContent).toBe("/opt/workmainzsh");
    expect(
      [...(chips?.children ?? [])].map((c) => c.getAttribute("title")),
    ).toEqual(["macOS", "/opt/work", "Branch: main", null]);
  });

  it("hands the shell input the terminal, its mode, the theme and the controller", async () => {
    const props = blockTab();
    render(<WorkspaceInputBar {...props} />);
    const input = await screen.findByTestId("shell-input");
    expect(shell.last).toMatchObject({
      leafId: 7,
      mode: "prompt",
      focused: true,
      themeKey: "dark:hylla:0",
    });
    expect(shell.last?.getCwd).toBe(block.getCwd);

    fireEvent.click(input);
    expect(block.submitCommand).toHaveBeenCalledExactlyOnceWith("ls -la");

    fireEvent.keyDown(input, { key: "c", ctrlKey: true });
    expect(block.interrupt).toHaveBeenCalledOnce();
  });

  it("looks up the branch again when a command ends", async () => {
    const props = blockTab();
    const { rerender } = render(<WorkspaceInputBar {...props} />);
    await screen.findByTestId("shell-input");
    expect(lastBranchCall()).toEqual(["/Users/me/code/hylla", 0]);

    block.mode = "running";
    rerender(<WorkspaceInputBar {...props} />);
    expect(screen.getByTestId("shell-input").dataset.mode).toBe("running");
    expect(lastBranchCall()).toEqual(["/Users/me/code/hylla", 0]);

    block.mode = "prompt";
    rerender(<WorkspaceInputBar {...props} />);
    await act(async () => {});
    expect(lastBranchCall()).toEqual(["/Users/me/code/hylla", 1]);
  });

  it("keeps the shell input when the Shell and AI toggle event fires", async () => {
    const props = blockTab();
    render(<WorkspaceInputBar {...props} />);
    await screen.findByTestId("shell-input");
    const before = bar().outerHTML;
    act(() => {
      window.dispatchEvent(new Event("hylla:toggle-block-input"));
    });
    await act(async () => {});
    expect(bar().outerHTML).toBe(before);
    expect(screen.getByTestId("shell-input").dataset.focused).toBe("true");
  });

  it("is a closed, empty bar on a plain terminal tab", () => {
    const props = blockTab({ isBlockTab: false });
    render(<WorkspaceInputBar {...props} />);
    expect(bar().outerHTML).toMatchInlineSnapshot(
      `"<div data-ai-input-bar="true" data-state="closed" class="hylla-reveal" aria-hidden="true"><div></div></div>"`,
    );
    expect(lastBranchCall()).toEqual(["/Users/me/code/hylla", 0]);
  });

  it("is an empty bar on a tab that is not a terminal, open only with the chat panel flag", () => {
    const props = blockTab({
      isBlockTab: false,
      isTerminalTab: false,
      activeLeafId: null,
      panelOpen: true,
    });
    render(<WorkspaceInputBar {...props} />);
    expect(bar().outerHTML).toMatchInlineSnapshot(
      `"<div data-ai-input-bar="true" data-state="open" class="hylla-reveal" aria-hidden="false"><div></div></div>"`,
    );
    expect(lastBranchCall()).toEqual([null, 0]);
  });

  it("draws chips but no shell input on a block tab with no terminal yet", () => {
    const props = blockTab({ activeLeafId: null });
    render(<WorkspaceInputBar {...props} />);
    expect(screen.queryByTestId("shell-input")).toBeNull();
    expect(bar().dataset.state).toBe("open");
    expect(bar().querySelector(".flex.flex-wrap")?.children).toHaveLength(4);
  });
});
