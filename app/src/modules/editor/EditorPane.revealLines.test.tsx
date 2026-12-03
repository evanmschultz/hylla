// @vitest-environment jsdom

import { ThemeProvider } from "@/modules/theme";
import { EditorView } from "@codemirror/view";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { cleanup, render, waitFor } from "@testing-library/react";
import { createRef } from "react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { EditorPane, type EditorPaneHandle } from "./EditorPane";

const FILE = "one\ntwo\nthree\nfour\nfive";

// The editor and its document run for real. Only the desktop answers, through
// Tauri's own IPC mock, installed before any module loads: some listen for
// desktop events as they are imported.
function answer(cmd: string): unknown {
  return cmd === "fs_read_file"
    ? {
        kind: "text",
        content: FILE,
        size: FILE.length,
        mtime: 0,
        version: "v1",
      }
    : null;
}
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

beforeEach(() => {
  mockWindows("main");
  mockIPC((cmd) => answer(cmd), { shouldMockEvents: true });
});

beforeAll(() => {
  // CodeMirror measures text with these; jsdom draws nothing.
  Range.prototype.getClientRects ??= () =>
    ({ length: 0, item: () => null }) as unknown as DOMRectList;
  Range.prototype.getBoundingClientRect ??= () => new DOMRect();
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

afterEach(async () => {
  cleanup();
  // Unmounting unlistens asynchronously; the mocks it calls must still exist.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

/**
 * The editor's view once its file is read. `asked` of its handle runs at
 * once, while the file is still being read, when `early`; else after.
 */
async function editor(asked: (h: EditorPaneHandle) => void, early = false) {
  const ref = createRef<EditorPaneHandle>();
  const { container } = render(
    <ThemeProvider>
      <EditorPane ref={ref} path="/w/five.txt" />
    </ThemeProvider>,
  );
  const handle = () => {
    if (!ref.current) throw new Error("no handle");
    return ref.current;
  };
  if (early) asked(handle());
  const view = await waitFor(() => {
    const el = container.querySelector(".cm-content");
    const found = el instanceof HTMLElement && EditorView.findFromDOM(el);
    if (!found || found.state.doc.toString() !== FILE)
      throw new Error("editor not up yet");
    return found;
  });
  if (!early) asked(handle());
  return view;
}

describe("the editor's handle", () => {
  it("selects whole lines from the first asked to the last", async () => {
    const view = await editor((h) => h.revealLines(2, 4));
    await waitFor(() => {
      const { from, to } = view.state.selection.main;
      expect(view.state.sliceDoc(from, to)).toBe("two\nthree\nfour");
    });
  });

  it("keeps a range past the end inside the file", async () => {
    const view = await editor((h) => h.revealLines(4, 99));
    await waitFor(() => {
      const { from, to } = view.state.selection.main;
      expect(view.state.sliceDoc(from, to)).toBe("four\nfive");
    });
  });

  it("holds a range asked while the file is still being read", async () => {
    const view = await editor((h) => h.revealLines(2, 3), true);
    await waitFor(() => {
      const { from, to } = view.state.selection.main;
      expect(view.state.sliceDoc(from, to)).toBe("two\nthree");
    });
  });

  it("goes to one line with nothing selected, asked while the file is read", async () => {
    const view = await editor((h) => h.gotoLine(3), true);
    await waitFor(() => {
      const { from, to } = view.state.selection.main;
      expect([from, to]).toEqual([8, 8]);
    });
  });
});
