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
  listenError: null as unknown,
}));
const ipc = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: unknown }[],
  // What `file_drop_kept` answers: null where the app kept nothing.
  kept: null as { paths: string[]; problems: string[] } | null,
}));
const toasts = vi.hoisted(() => ({ errors: [] as string[] }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent(cb: (e: { payload: DropPayload }) => void) {
      if (drag.listenError !== null) return Promise.reject(drag.listenError);
      drag.handler = cb;
      return Promise.resolve(() => {});
    },
  }),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: unknown) => {
    ipc.calls.push({ cmd, args });
    return cmd === "file_drop_kept" ? ipc.kept : undefined;
  },
}));
vi.mock("sonner", () => ({
  toast: { error: (m: string) => toasts.errors.push(m) },
}));

const { clipboardFailure } = await import(
  "@/modules/terminal/lib/terminalClipboard"
);

afterEach(() => {
  cleanup();
  drag.handler = null;
  drag.listenError = null;
  ipc.calls = [];
  ipc.kept = null;
  toasts.errors = [];
  document.body.innerHTML = "";
});

async function render() {
  document.body.innerHTML = `<div data-explorer-drop>
      <div data-fs-path="/p/src" id="src"></div>
    </div>`;
  const src = document.getElementById("src") as HTMLElement;
  document.elementFromPoint = () => src;
  const { useExplorerFileDrop } = await import("./useExplorerFileDrop");
  const onCopied = vi.fn();
  renderHook(() =>
    useExplorerFileDrop({
      rootPath: "/p",
      isDir: () => true,
      onCopied,
    }),
  );
  await new Promise((r) => setTimeout(r, 0));
  return onCopied;
}

async function drop(paths: string[]) {
  expect(drag.handler).not.toBeNull();
  drag.handler?.({
    payload: { type: "drop", paths, position: { x: 5, y: 5 } },
  });
  await new Promise((r) => setTimeout(r, 0));
}

const copies = () => ipc.calls.filter((c) => c.cmd === "fs_copy");

// A drop the explorer cannot copy must say why, in its own toast: the
// terminal's drop alert belongs to the terminal.
describe("an OS drop on the explorer that cannot be copied", () => {
  it("says the drop carried no file path, and copies nothing", async () => {
    await render();
    await drop([]);
    expect(copies()).toEqual([]);
    expect(toasts.errors).toHaveLength(1);
    expect(toasts.errors[0]).toMatch(/no file path/);
    expect(clipboardFailure()).toBeNull();
  });

  it("says why an item could not be kept, and copies nothing", async () => {
    ipc.kept = { paths: [], problems: ["The dropped file was deleted."] };
    await render();
    await drop(["/var/folders/x/T/TemporaryItems/s.png"]);
    expect(copies()).toEqual([]);
    expect(toasts.errors).toEqual(["The dropped file was deleted."]);
  });

  it("names a listener failure and logs its native detail", async () => {
    const detail = "drag-drop permission denied";
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      drag.listenError = detail;
      await render();
      expect(toasts.errors).toEqual([
        "Dropped files cannot be received. Try opening the folder again.",
      ]);
      expect(logged).toHaveBeenCalledExactlyOnceWith(
        "filesystem drop listener failed:",
        detail,
      );
      expect(clipboardFailure()).toBeNull();
    } finally {
      logged.mockRestore();
    }
  });
});

describe("an OS drop on the explorer that is copied", () => {
  it("copies Tauri's paths when the app kept nothing", async () => {
    const onCopied = await render();
    await drop(["/Users/me/a.png"]);
    expect(copies()).toMatchObject([
      { args: { sources: ["/Users/me/a.png"], destDir: "/p/src" } },
    ]);
    expect(onCopied).toHaveBeenCalledWith("/p/src");
  });

  // The kept copy, never the staged file macOS removes once the drag ends.
  it("copies the file the app kept at the drop", async () => {
    ipc.kept = { paths: ["/data/drops/1-ab/s.png"], problems: [] };
    const onCopied = await render();
    await drop(["/var/folders/x/T/TemporaryItems/s.png"]);
    expect(ipc.calls[0]).toEqual({
      cmd: "file_drop_kept",
      args: { cwd: null },
    });
    expect(copies()).toMatchObject([
      { args: { sources: ["/data/drops/1-ab/s.png"], destDir: "/p/src" } },
    ]);
    expect(onCopied).toHaveBeenCalledWith("/p/src");
    expect(toasts.errors).toEqual([]);
  });
});
