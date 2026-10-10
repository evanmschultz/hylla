import type { CommandPaletteActionContext } from "@/modules/command-palette/commands";
import type { Tab } from "@/modules/tabs";
import { afterEach, describe, expect, it, vi } from "vitest";
// Transforms the graph `load` re-imports while collecting, where no test
// timeout runs; cold, under load, it costs tens of seconds inside a spec.
import "@/modules/command-palette/commands";

const noop = () => {};
function ctx(
  tabs: Tab[],
  activeId: number,
  saveActiveFile: () => void,
): CommandPaletteActionContext {
  return {
    tabs,
    activeId,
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
    saveActiveFile,
    spaces: [],
    activeSpaceId: null,
    openSpacesOverview: noop,
    newSpace: noop,
    switchSpace: noop,
  };
}

const editorTab = {
  id: 7,
  kind: "editor",
  path: "/w/hv-note.txt",
  title: "hv-note.txt",
  dirty: true,
  spaceId: "default",
} as unknown as Tab;
const terminalTab = {
  id: 3,
  kind: "terminal",
  title: "zsh",
  paneTree: { kind: "leaf", id: 3 },
  spaceId: "default",
} as unknown as Tab;

async function load(mode: string) {
  vi.stubEnv("MODE", mode);
  vi.resetModules();
  return import("@/modules/command-palette/commands");
}

describe("palette 'Save file' on every build", () => {
  afterEach(() => vi.unstubAllEnvs());

  for (const mode of ["mobile", "development", "production"]) {
    it(`${mode}: entry exists and runs the active editor's save path`, async () => {
      const commands = await load(mode);
      const save = vi.fn();
      const item = commands
        .createCommandItems(ctx([editorTab], 7, save))
        .find((i) => i.id === "editor.save");
      expect(item?.title).toBe("Save file");
      expect(item?.disabledReason).toBeUndefined();
      item?.run();
      expect(save).toHaveBeenCalledTimes(1);
    });
  }

  it("is disabled, naming why, when the active tab is not a file", async () => {
    const commands = await load("mobile");
    const item = commands
      .createCommandItems(ctx([terminalTab], 3, vi.fn()))
      .find((i) => i.id === "editor.save");
    expect(item?.disabledReason).toBe("No file open");
  });
});
