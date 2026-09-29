// @vitest-environment jsdom
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

type DropPayload = {
  type: "enter" | "over" | "drop" | "leave";
  paths?: string[];
  position?: { x: number; y: number };
};

const drag = vi.hoisted(() => ({
  handler: null as ((e: { payload: DropPayload }) => void) | null,
}));
const copies = vi.hoisted(() => ({ destDirs: [] as string[] }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent(cb: (e: { payload: DropPayload }) => void) {
      drag.handler = cb;
      return Promise.resolve(() => {});
    },
  }),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: { destDir: string }) => {
    if (cmd === "fs_copy") copies.destDirs.push(args.destDir);
  },
}));
vi.mock("@/modules/workspace", () => ({
  currentWorkspaceEnv: () => ({ kind: "local" }),
}));

afterEach(() => {
  cleanup();
  drag.handler = null;
  copies.destDirs = [];
  document.body.innerHTML = "";
  document.documentElement.style.removeProperty("--app-zoom");
  vi.unstubAllGlobals();
});

// A copy into the wrong folder is a silent data mistake: the file lands
// somewhere the user did not point at. Two folder rows sit one above the other,
// so a drop point read at the wrong scale picks the other folder.
describe("an OS file drop on the explorer under page zoom", () => {
  it.each([
    [0.5, 1],
    [1.5, 3],
    [2, 4],
  ])("copies into the folder under the cursor at %sx zoom", async (zoom, dpr) => {
    vi.stubGlobal("innerWidth", Math.round(800 / zoom));
    vi.stubGlobal("innerHeight", Math.round(600 / zoom));
    vi.stubGlobal("devicePixelRatio", dpr);
    document.documentElement.style.setProperty("--app-zoom", String(zoom));

    document.body.innerHTML = `<div data-explorer-drop>
        <div data-fs-path="/p/src" id="src"></div>
        <div data-fs-path="/p/docs" id="docs"></div>
      </div>`;
    const src = document.getElementById("src") as HTMLElement;
    const docs = document.getElementById("docs") as HTMLElement;
    // Rows are 22 CSS px tall: src at y 0-21, docs at y 22-43.
    document.elementFromPoint = (_x: number, y: number) =>
      y < 22 ? src : y < 44 ? docs : null;

    const { useExplorerFileDrop } = await import("./useExplorerFileDrop");
    const onCopied = vi.fn();
    renderHook(() =>
      useExplorerFileDrop({
        rootPath: "/p",
        isDir: () => true,
        onCopied,
      }),
    );
    await Promise.resolve();
    expect(drag.handler).not.toBeNull();

    for (const [cssY, dir] of [
      [10, "/p/src"],
      [33, "/p/docs"],
    ] as const) {
      drag.handler?.({
        payload: {
          type: "drop",
          paths: ["/tmp/a.txt"],
          position: { x: 40 * zoom, y: cssY * zoom },
        },
      });
      await Promise.resolve();
      expect(copies.destDirs.pop()).toBe(dir);
    }
  });
});
