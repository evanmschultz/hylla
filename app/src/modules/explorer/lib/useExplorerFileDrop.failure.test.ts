// @vitest-environment jsdom
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

type DropPayload = {
  type: "enter" | "over" | "drop" | "leave";
  paths?: string[];
  position?: { x: number; y: number };
};

// Tauri's drag-drop listener and IPC: the boundary this test stands in for.
const drag = vi.hoisted(() => ({
  handler: null as ((e: { payload: DropPayload }) => void) | null,
}));
const ipc = vi.hoisted(() => ({ calls: [] as string[] }));
const toasts = vi.hoisted(() => ({ errors: [] as string[] }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent(cb: (e: { payload: DropPayload }) => void) {
      drag.handler = cb;
      return Promise.resolve(() => {});
    },
  }),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) => {
    ipc.calls.push(cmd);
  },
}));
vi.mock("sonner", () => ({
  toast: { error: (m: string) => toasts.errors.push(m) },
}));

afterEach(() => {
  cleanup();
  drag.handler = null;
  ipc.calls = [];
  toasts.errors = [];
  document.body.innerHTML = "";
});

async function mounted() {
  document.body.innerHTML = `<div data-explorer-drop>
      <div data-fs-path="/p/src" id="src"></div>
    </div>`;
  const src = document.getElementById("src") as HTMLElement;
  document.elementFromPoint = () => src;
  const { useExplorerFileDrop } = await import("./useExplorerFileDrop");
  renderHook(() =>
    useExplorerFileDrop({
      rootPath: "/p",
      isDir: () => true,
      onCopied: vi.fn(),
    }),
  );
  await Promise.resolve();
  expect(drag.handler).not.toBeNull();
}

// A drop the explorer cannot copy must say why: a drag of a picture that is
// not a saved file arrives with no path, and a silent drop reads as broken.
describe("an OS drop on the explorer that cannot be copied", () => {
  it("says the drop carried no file path, and copies nothing", async () => {
    await mounted();
    drag.handler?.({
      payload: { type: "drop", paths: [], position: { x: 5, y: 5 } },
    });
    await Promise.resolve();
    expect(ipc.calls).toEqual([]);
    expect(toasts.errors).toHaveLength(1);
    expect(toasts.errors[0]).toMatch(/no file path/);
  });
});
