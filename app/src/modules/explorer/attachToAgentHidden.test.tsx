// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

const { ROOT } = vi.hoisted(() => ({ ROOT: "/proj" }));

vi.mock("./lib/useFileTree", () => {
  const nodes = {
    [ROOT]: {
      status: "loaded",
      entries: [
        {
          name: "main.ts",
          kind: "file",
          size: 1,
          mtime: 0,
          gitignored: false,
          protected: false,
        },
      ],
    },
  };
  const expanded = new Set<string>();
  const noop = () => {};
  const tree = {
    nodes,
    expanded,
    renaming: null,
    pendingCreate: null,
    toggle: noop,
    expand: noop,
    beginRename: noop,
    commitRename: noop,
    cancelRename: noop,
    beginCreate: noop,
    commitCreate: noop,
    cancelCreate: noop,
    deletePath: async () => {},
    movePath: async () => {},
    refresh: noop,
  };
  return {
    useFileTree: () => tree,
    joinPath: (parent: string, name: string) => `${parent}/${name}`,
  };
});
vi.mock("./lib/useGitStatus", () => ({
  useGitStatus: () => ({ lookup: () => null }),
}));
vi.mock("./lib/useExplorerDnd", () => ({
  useExplorerDnd: () => ({
    dropTargetDir: null,
    onPointerDown: () => {},
    onClickCapture: () => {},
    dragLabel: null,
    ghostRef: { current: null },
  }),
}));
vi.mock("./lib/useExplorerFileDrop", () => ({
  useExplorerFileDrop: () => ({ externalTargetDir: null }),
}));
// jsdom lays nothing out, so the real virtualizer would mount no rows at all.
vi.mock("@tanstack/react-virtual", () => ({
  defaultRangeExtractor: () => [],
  useVirtualizer: ({ count }: { count: number }) => ({
    getTotalSize: () => count * 24,
    getVirtualItems: () =>
      Array.from({ length: count }, (_, index) => ({
        index,
        key: index,
        size: 24,
        start: index * 24,
      })),
    scrollToIndex: () => {},
  }),
}));
vi.mock("./lib/iconResolver", () => ({
  fileIconUrl: () => "file.svg",
  folderIconUrl: () => "folder.svg",
}));
vi.mock("@/modules/settings/preferences", () => {
  const state = { explorerGitDecorations: false, showHidden: false };
  const usePreferencesStore = (sel: (s: typeof state) => unknown) => sel(state);
  return { usePreferencesStore };
});
vi.mock("@/modules/shortcuts", () => ({ useGlobalShortcuts: () => {} }));
vi.mock("@/modules/workspace", () => ({
  currentWorkspaceEnv: () => ({ kind: "local" }),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) => {
    if (cmd !== "fs_search") throw new Error(`unexpected ${cmd}`);
    return {
      hits: [
        {
          path: `${ROOT}/main.ts`,
          rel: "main.ts",
          name: "main.ts",
          is_dir: false,
        },
      ],
      truncated: false,
      skipped_protected: [],
    };
  },
}));

import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import { FileExplorer } from "./FileExplorer";

beforeAll(() => {
  // Radix measures its popper and scroll area with these.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(cleanup);

// App always hands the explorer its attach handler; the explorer is the one
// gate, for its tree menu and for the search hits it renders.
describe("the explorer offers no 'Attach to Agent'", () => {
  it("in a file's menu or a search hit's menu", async () => {
    expect(AI_CHAT_ON_THIS_BUILD).toBe(false);
    const attach = vi.fn();
    render(
      <FileExplorer
        rootPath={ROOT}
        onOpenFile={() => {}}
        onAttachToAgent={attach}
      />,
    );

    const row = document.querySelector(`[data-fs-path="${ROOT}/main.ts"]`);
    expect(row).not.toBeNull();
    fireEvent.contextMenu(row as Element);
    const fileMenu = await screen.findByRole("menu");
    // Control: this is the file's own menu, not the empty-space one.
    expect(fileMenu.textContent).toContain("Copy Relative Path");
    expect(fileMenu.textContent).not.toContain("Attach to Agent");
    fireEvent.keyDown(fileMenu, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());

    fireEvent.click(screen.getByRole("button", { name: "Search files" }));
    fireEvent.change(screen.getByPlaceholderText("Search files…"), {
      target: { value: "main" },
    });
    const hit = await screen.findByTitle(`${ROOT}/main.ts`, undefined, {
      timeout: 2_000,
    });
    fireEvent.contextMenu(hit);
    const hitMenu = await screen.findByRole("menu");
    // Control: the search hit's menu opened with its own entries.
    expect(hitMenu.textContent).toContain("Copy Path");
    expect(hitMenu.textContent).not.toContain("Attach to Agent");
    expect(attach).not.toHaveBeenCalled();
  });
});
