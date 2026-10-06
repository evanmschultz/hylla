import { beforeEach, describe, expect, it, vi } from "vitest";

type TauriDrop = {
  type: "enter" | "over" | "drop" | "leave";
  paths?: string[];
  position?: { x: number; y: number };
};

// Tauri's IPC, its drag-drop listener and its event bus: the boundary this
// test stands in for, on a Mac.
const tauri = vi.hoisted(() => ({
  capture: true as boolean | Error,
  dragDrop: null as ((e: { payload: TauriDrop }) => void) | null,
  listened: new Map<string, (e: { payload: unknown }) => void>(),
  stopped: [] as string[],
}));
vi.mock("@tauri-apps/plugin-os", () => ({ platform: () => "macos" }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) => {
    if (cmd !== "file_drop_capture") throw new Error(`unexpected ${cmd}`);
    if (tauri.capture instanceof Error) throw tauri.capture;
    return tauri.capture;
  },
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent(cb: (e: { payload: TauriDrop }) => void) {
      tauri.dragDrop = cb;
      return Promise.resolve(() => tauri.stopped.push("tauri"));
    },
  }),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({
    listen(event: string, cb: (e: { payload: unknown }) => void) {
      tauri.listened.set(event, cb);
      return Promise.resolve(() => tauri.stopped.push(event));
    },
  }),
}));

const { FILE_DROP_EVENT, listenFileDrops } = await import("./fileDrop");

function recorder() {
  const hovers: unknown[] = [];
  const drops: unknown[] = [];
  return {
    hovers,
    drops,
    on: {
      hover: (p: unknown) => hovers.push(p),
      drop: (d: unknown) => drops.push(d),
    },
  };
}

beforeEach(() => {
  tauri.capture = true;
  tauri.dragDrop = null;
  tauri.listened.clear();
  tauri.stopped = [];
});

describe("a drop on a Mac whose drop catcher runs", () => {
  it("acts on the catcher's kept files, and Tauri's drop only ends the hover", async () => {
    const r = recorder();
    const stop = await listenFileDrops(r.on);
    tauri.dragDrop?.({ payload: { type: "over", position: { x: 3, y: 4 } } });
    // The thumbnail's staging path, already deleted by the time Tauri's
    // drop arrives: it must not be acted on.
    tauri.dragDrop?.({
      payload: {
        type: "drop",
        paths: ["/private/var/folders/x/T/TemporaryItems/s.png"],
        position: { x: 3, y: 4 },
      },
    });
    const kept = {
      position: { x: 3, y: 4 },
      paths: ["/data/drops/1-ab/s.png"],
      problems: [],
    };
    tauri.listened.get(FILE_DROP_EVENT)?.({ payload: kept });
    expect(r.hovers).toEqual([{ x: 3, y: 4 }, null]);
    expect(r.drops).toEqual([kept]);
    stop();
    expect(tauri.stopped.sort()).toEqual([FILE_DROP_EVENT, "tauri"].sort());
  });
});

describe("a drop on a Mac whose drop catcher did not start", () => {
  it("uses Tauri's drop and says why on every drop", async () => {
    tauri.capture = new Error("the main window has no web view");
    const r = recorder();
    await listenFileDrops(r.on);
    expect(tauri.listened.size).toBe(0);
    tauri.dragDrop?.({
      payload: { type: "drop", paths: ["/a"], position: { x: 1, y: 1 } },
    });
    expect(r.drops).toEqual([
      {
        position: { x: 1, y: 1 },
        paths: ["/a"],
        problems: [
          "Hylla is not catching dropped files: the main window has no web view",
        ],
      },
    ]);
  });
});
