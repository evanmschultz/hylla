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

// The explorer and everything it is built from run for real. Only what is
// outside the app is answered here: the desktop's commands, in their own
// reply shapes, and the window's events.
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: Record<string, unknown>) => {
    switch (cmd) {
      case "fs_read_dir":
        if (args.path !== ROOT) throw new Error(`no such folder: ${args.path}`);
        return [
          {
            name: "main.ts",
            kind: "file",
            size: 1,
            mtime: 0,
            gitignored: false,
            protected: false,
          },
        ];
      case "fs_canonicalize":
        return args.path;
      case "fs_watch_add":
        return {
          outcomes: (
            args.leaseRequests as {
              requestId: string;
              leaseId: string;
              path: string;
            }[]
          ).map((r) => ({
            requestId: r.requestId,
            leaseId: r.leaseId,
            status: "accepted",
            canonical: r.path,
            message: null,
          })),
        };
      case "fs_watch_remove":
        return {
          outcomes: (
            (args.leaseReleases as { leaseId: string }[] | undefined) ?? []
          ).map((r) => ({
            requestId: null,
            leaseId: r.leaseId,
            status: "accepted",
            canonical: null,
            message: null,
          })),
        };
      case "fs_search":
        return {
          hits: [
            {
              path: `${ROOT}/main.ts`,
              rel: "main.ts",
              name: "main.ts",
              is_dir: false,
              score: 140,
            },
          ],
          total: 1,
          truncated: false,
          scan_limit: 50_000,
          skipped_protected: [],
        };
      default:
        throw new Error(`unexpected command ${cmd}`);
    }
  },
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({ listen: async () => () => {} }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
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
    measure: () => {},
  }),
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

    // The listing arrives from the desktop a moment after the first render.
    const row = await waitFor(() => {
      const found = document.querySelector(`[data-fs-path="${ROOT}/main.ts"]`);
      if (!found) throw new Error("main.ts is not listed yet");
      return found;
    });
    fireEvent.contextMenu(row);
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
