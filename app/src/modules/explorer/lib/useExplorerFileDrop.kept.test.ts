// @vitest-environment jsdom
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// A Mac whose drop catcher runs: Tauri's IPC, drag-drop listener and event
// bus are the boundary this test stands in for.
const tauri = vi.hoisted(() => ({
  kept: null as ((e: { payload: unknown }) => void) | null,
  copies: [] as unknown[],
}));
const toasts = vi.hoisted(() => ({ errors: [] as string[] }));
vi.mock("@tauri-apps/plugin-os", () => ({ platform: () => "macos" }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: unknown) => {
    if (cmd === "file_drop_capture") return true;
    tauri.copies.push(args);
  },
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: () => Promise.resolve(() => {}),
  }),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({
    listen(_event: string, cb: (e: { payload: unknown }) => void) {
      tauri.kept = cb;
      return Promise.resolve(() => {});
    },
  }),
}));
vi.mock("sonner", () => ({
  toast: { error: (m: string) => toasts.errors.push(m) },
}));

afterEach(() => {
  cleanup();
  tauri.kept = null;
  tauri.copies = [];
  toasts.errors = [];
  document.body.innerHTML = "";
});

async function dropOnFolder(paths: string[], problems: string[]) {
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
  await new Promise((r) => setTimeout(r, 0));
  expect(tauri.kept).not.toBeNull();
  tauri.kept?.({ payload: { position: { x: 5, y: 5 }, paths, problems } });
  await Promise.resolve();
}

describe("a drop the app caught, on an explorer folder", () => {
  it("copies the saved screenshot into the folder", async () => {
    await dropOnFolder(["/data/drops/1-ab/s.png"], []);
    expect(tauri.copies).toMatchObject([
      { sources: ["/data/drops/1-ab/s.png"], destDir: "/p/src" },
    ]);
    expect(toasts.errors).toEqual([]);
  });

  it("says why an item could not be kept, once, and copies nothing", async () => {
    await dropOnFolder(
      [],
      ["Hylla cannot receive files sent by this app yet."],
    );
    expect(tauri.copies).toEqual([]);
    expect(toasts.errors).toEqual([
      "Hylla cannot receive files sent by this app yet.",
    ]);
  });
});
