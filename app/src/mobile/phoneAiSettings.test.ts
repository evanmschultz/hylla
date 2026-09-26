import type { CommandPaletteActionContext } from "@/modules/command-palette/commands";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
// Transforms the graph `load` re-imports while collecting, where no test
// timeout runs; cold, under load, it costs tens of seconds inside a spec.
import "@/modules/command-palette/commands";
import "@/modules/settings/openSettingsWindow";

// Hoisted: the mocks' factories run when the warm-up imports load.
const invoke = vi.hoisted(() => vi.fn(async () => undefined));
const toast = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("sonner", () => ({ toast }));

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
  return { commands, settings };
}

describe("phone build: no ai.toggle, no open_settings_window", () => {
  beforeEach(() => {
    invoke.mockClear();
    toast.mockClear();
  });
  afterEach(() => vi.unstubAllEnvs());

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
    expect(invoke).not.toHaveBeenCalled();
    expect(toast).not.toHaveBeenCalled();
    expect(useSettingsSheet.getState().open).toBe(true);
  });

  it("desktop control: ai.toggle present and settings window invoked", async () => {
    const { commands, settings } = await load("development");
    const ids = commands.createCommandItems(ctx()).map((i) => i.id);
    expect(ids).toContain("ai.toggle");
    await settings.openSettingsWindow("models");
    expect(invoke).toHaveBeenCalledWith("open_settings_window", {
      tab: "models",
    });
    expect(toast).not.toHaveBeenCalled();
  });
});
