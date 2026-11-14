// @vitest-environment jsdom
import {
  DesktopIpc,
  DesktopShells,
  installTerminalHost,
  layOutCells,
  mountSession,
} from "@/modules/terminal/terminalBoundary.test-support";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock(
  "@xterm/addon-webgl",
  () => import("@/modules/terminal/terminalBoundary.test-support"),
);

// The desktop across Tauri's IPC is the only stand-in: a shell that prints
// nothing, so a new block terminal is as empty as on first run. Installed
// before the modules under test load, since they subscribe as they load.
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering(() => null));
installTerminalHost();
layOutCells({ width: 8, height: 20 });

const { BlockWatermark } = await import(
  "@/modules/terminal/block/BlockWatermark"
);
const { ShortcutsSection } = await import(
  "@/settings/sections/ShortcutsSection"
);

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

async function freshSettingsTabs(mode: string): Promise<string[]> {
  vi.stubEnv("MODE", mode);
  vi.resetModules();
  return (
    await import("@/modules/settings/settingsSheet")
  ).visibleSettingsTabs();
}

describe("no build offers an in-app AI chat", () => {
  it("settings has no Agents tab; the desktop keeps Models for Hylla's own", async () => {
    const desktop = await freshSettingsTabs("production");
    expect(desktop).not.toContain("agents");
    expect(desktop).toContain("models");
    expect(await freshSettingsTabs("mobile")).not.toContain("agents");
  });

  it("the block terminal's first-run hints never mention AI", async () => {
    // A real block terminal on a shell that has printed nothing yet. The
    // hints are drawn whatever the session's state; only their fade differs.
    const pane = await mountSession(1, { blocks: true });
    try {
      render(<BlockWatermark leafId={1} subscribe={() => () => {}} />);
      // Control: the hints did render, so an absent AI line means something.
      expect(
        await screen.findByText("Browse your command history"),
      ).toBeTruthy();
      expect(screen.queryByText(/\bAI\b/)).toBeNull();
    } finally {
      pane.close();
    }
  });

  // Pinned here, not read from any list of chat keys: a key brought back must
  // turn this red.
  it("the shortcut list offers no key that only reaches the chat", () => {
    const view = render(<ShortcutsSection />);
    for (const label of [
      "Toggle AI agent",
      "Toggle AI chat window",
      "Ask AI about selection",
      "Trigger AI completion",
      "Toggle Shell / AI input",
    ]) {
      expect(screen.queryByText(label)).toBeNull();
    }
    expect(view.container.textContent).not.toMatch(/\bAI\b/);
    // Control: terminal coding agents are not the chat, and stay listed.
    expect(screen.getByText("Jump to agent needing attention")).toBeTruthy();
  });

  it("the shortcut list has no AI heading left over", () => {
    render(<ShortcutsSection />);
    // Control: group headings render, so a missing one means something.
    expect(screen.getByText("Terminal", { exact: true })).toBeTruthy();
    expect(screen.queryByText("AI", { exact: true })).toBeNull();
  });
});
