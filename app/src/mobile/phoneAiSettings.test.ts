// @vitest-environment jsdom

import type { CommandPaletteActionContext } from "@/modules/command-palette/commands";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Hoisted: the mock's factory runs when the warm-up imports load.
const toast = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast }));

/**
 * Every command the page sent the desktop, at the IPC boundary. The desktop
 * registers `open_settings_window` in its shipped handler list, which
 * `app/src-tauri/tests/shipped_commands.rs` locks.
 */
let invoked: [string, unknown][] = [];
const runtime = () =>
  mockIPC((cmd, args) => {
    invoked.push([cmd, args]);
    return null;
  });

// Modules in this graph listen at load, so the runtime is there first. The
// imports transform the graph `load` re-imports while collecting, where no
// test timeout runs; cold, under load, it costs tens of seconds inside a spec.
runtime();
await import("@/modules/command-palette/commands");
await import("@/modules/settings/openSettingsWindow");

const noop = () => {};
function ctx(): CommandPaletteActionContext {
  return {
    tabs: [],
    activeId: 0,
    searchTarget: null,
    explorerRoot: null,
    home: null,
    openNewTab: noop,
    openNewBlock: noop,
    openNewPrivate: noop,
    openNewEditor: noop,
    openNewPreview: noop,
    openGitGraph: noop,
    openGraph: noop,
    openKanban: noop,
    runWorkflow: noop,
    toggleSourceControl: noop,
    closeActiveTabOrPane: noop,
    splitPaneRight: noop,
    splitPaneDown: noop,
    resetTerminal: noop,
    openTerminalSessions: noop,
    focusSearch: noop,
    focusExplorerSearch: noop,
    toggleSidebar: noop,
    toggleAi: noop,
    askAiSelection: noop,
    openSettings: noop,
    openKeyboardShortcuts: noop,
    saveActiveFile: noop,
    spaces: [],
    activeSpaceId: null,
    openSpacesOverview: noop,
    newSpace: noop,
    switchSpace: noop,
  };
}

async function load(mode: string) {
  vi.stubEnv("MODE", mode);
  vi.resetModules();
  const commands = await import("@/modules/command-palette/commands");
  const settings = await import("@/modules/settings/openSettingsWindow");
  // What the graph asks while it loads (its listeners, its paths) is not what
  // opening settings asks, so only what follows the load is read.
  await new Promise((r) => setTimeout(r, 0));
  invoked = [];
  return { commands, settings };
}

describe("no ai.toggle on any build; the phone never opens a settings window", () => {
  beforeEach(() => {
    runtime();
    invoked = [];
    toast.mockClear();
  });
  afterEach(() => {
    vi.unstubAllEnvs();
    clearMocks();
  });

  it("phone palette registers no ai.* command", async () => {
    const { commands } = await load("mobile");
    const ids = commands.createCommandItems(ctx()).map((i) => i.id);
    expect(ids).toContain("settings.open");
    expect(ids.filter((id) => id.startsWith("ai."))).toEqual([]);
  });

  it("phone settings never invokes open_settings_window and opens the in-app sheet", async () => {
    const { settings } = await load("mobile");
    const { useSettingsSheet } = await import(
      "@/modules/settings/settingsSheet"
    );
    await settings.openSettingsWindow("models");
    await settings.openSettingsWindow();
    expect(invoked).toEqual([]);
    expect(toast).not.toHaveBeenCalled();
    expect(useSettingsSheet.getState().open).toBe(true);
  });

  // A keyword is searchable text: "hidden from ai" would surface a command by
  // promising a privacy boundary against a chat the build does not have.
  it("no palette command names AI in its title or keywords, on either build", async () => {
    for (const mode of ["mobile", "development"]) {
      const { commands } = await load(mode);
      const items = commands.createCommandItems(ctx());
      // Control: the private terminal is still offered.
      expect(items.map((i) => i.id)).toContain("tab.newPrivate");
      const mentions = items.filter((i) =>
        [i.title, ...(i.keywords ?? [])].some((w) => /\bai\b/i.test(w)),
      );
      expect({ mode, mentions: mentions.map((i) => i.id) }).toEqual({
        mode,
        mentions: [],
      });
    }
  });

  it("desktop control: no ai.* either, and settings opens its window", async () => {
    const { commands, settings } = await load("development");
    const ids = commands.createCommandItems(ctx()).map((i) => i.id);
    expect(ids).toContain("settings.open");
    expect(ids.filter((id) => id.startsWith("ai."))).toEqual([]);
    await settings.openSettingsWindow("models");
    expect(invoked).toEqual([["open_settings_window", { tab: "models" }]]);
    expect(toast).not.toHaveBeenCalled();
  });
});
