// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Tab } from "./lib/useTabs";
import { TabBar } from "./TabBar";

const noop = () => {};

function terminal(extra: Record<string, unknown> = {}): Tab {
  return {
    id: 1,
    kind: "terminal",
    spaceId: "default",
    title: "orch",
    paneTree: { kind: "leaf", id: 2 },
    activeLeafId: 2,
    ...extra,
  } as Tab;
}

function bar(tab: Tab, onSetLaunch = vi.fn()) {
  render(
    <TabBar
      tabs={[tab]}
      activeId={tab.id}
      onSelect={noop}
      onNew={noop}
      onNewBlock={noop}
      onNewPrivate={noop}
      onNewPreview={noop}
      onNewEditor={noop}
      onNewGitGraph={noop}
      onClose={noop}
      onPin={noop}
      onRename={noop}
      onSetLaunch={onSetLaunch}
      onReorder={noop}
    />,
  );
  return onSetLaunch;
}

function openMenu() {
  const trigger = document.querySelector("[data-tab-id='1']");
  if (!trigger) throw new Error("no tab");
  fireEvent.contextMenu(trigger);
}

function openDialog() {
  openMenu();
  fireEvent.click(screen.getByRole("menuitem", { name: /run on restart/i }));
  return screen.getByRole("dialog", { name: "Run on restart" });
}

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  Element.prototype.scrollIntoView ??= () => {};
  Element.prototype.hasPointerCapture ??= () => false;
  Element.prototype.releasePointerCapture ??= () => {};
});

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

describe("Run on restart", () => {
  it("saves the typed command for the tab", () => {
    const onSetLaunch = bar(terminal());
    const dialog = openDialog();
    const input = within(dialog).getByLabelText("Command");
    fireEvent.change(input, { target: { value: "  tmux new -A -s orch " } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(onSetLaunch).toHaveBeenCalledWith(1, "tmux new -A -s orch");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows the saved command, and Remove clears it", () => {
    const onSetLaunch = bar(
      terminal({ paneTree: { kind: "leaf", id: 2, launch: "tmux attach" } }),
    );
    const dialog = openDialog();
    expect(within(dialog).getByLabelText("Command")).toHaveProperty(
      "value",
      "tmux attach",
    );
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove" }));
    expect(onSetLaunch).toHaveBeenCalledWith(1, undefined);
  });

  it("refuses a control character out loud and saves nothing", () => {
    const onSetLaunch = bar(terminal());
    const dialog = openDialog();
    fireEvent.change(within(dialog).getByLabelText("Command"), {
      target: { value: "tmux\tattach" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(within(dialog).getByRole("alert").textContent).toBe(
      "Use one line of plain text.",
    );
    expect(onSetLaunch).not.toHaveBeenCalled();
  });

  it.each([
    ["a private tab, which is never saved", terminal({ private: true })],
    [
      "a tab mirroring a desktop session",
      terminal({ remote: { sessionId: 1 } }),
    ],
  ])("is not offered on %s", (_what, tab) => {
    bar(tab);
    openMenu();
    expect(screen.getByRole("menuitem", { name: "Rename" })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: /run on restart/i })).toBe(
      null,
    );
  });

  it("says up front that a saved command with a newline will not run", () => {
    bar(
      terminal({
        paneTree: { kind: "leaf", id: 2, launch: "echo one\ntouch two" },
      }),
    );
    const dialog = openDialog();
    expect(within(dialog).getByRole("alert").textContent).toBe(
      "The saved command will not run: it holds a control character.",
    );
  });

  it("is not offered in the phone build", () => {
    vi.stubEnv("MODE", "mobile");
    bar(terminal());
    openMenu();
    expect(screen.getByRole("menuitem", { name: "Rename" })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: /run on restart/i })).toBe(
      null,
    );
  });
});
