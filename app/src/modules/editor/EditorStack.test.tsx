// @vitest-environment jsdom

import { EditorView } from "@codemirror/view";
import { act, cleanup, render, waitFor } from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { usePreferencesStore } from "@/modules/settings/preferences";
import type { EditorTab } from "@/modules/tabs";
import { ThemeProvider } from "@/modules/theme";
import { EditorStack } from "./EditorStack";

// The stack, its editors, their documents and the settings store run for
// real. Only the desktop answers, through Tauri's own IPC mock, in its reply
// shapes. Installed before any module loads: some listen for desktop events
// as they are imported.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

/** Every file the desktop was asked to write, in order. */
let written: string[];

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

const mode = usePreferencesStore.getState().editorAutoSaveMode;
beforeEach(() => {
  written = [];
  usePreferencesStore.setState({ editorAutoSaveMode: "onFocusChange" });
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      switch (cmd) {
        case "fs_read_file":
          return {
            kind: "text",
            content: "disk",
            size: 4,
            mtime: 1,
            version: "v1",
          };
        case "fs_write_file":
          written.push(String(args.path));
          return { status: "saved", mtime: 2, version: "v2" };
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
});

afterEach(async () => {
  cleanup();
  // Unmounting unlistens asynchronously; the mocks it calls must still exist.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  usePreferencesStore.setState({ editorAutoSaveMode: mode });
});

function tab(id: number, path: string): EditorTab {
  return {
    id,
    spaceId: "s",
    kind: "editor",
    title: path,
    path,
    dirty: false,
    preview: false,
  };
}

const TABS = [tab(1, "/a.ts"), tab(2, "/b.ts")];

function stack(activeId: number) {
  return (
    <ThemeProvider>
      <EditorStack
        tabs={TABS}
        activeId={activeId}
        onDirtyChange={() => {}}
        registerHandle={() => {}}
        onCloseTab={() => {}}
        onSetMarkdownView={() => {}}
      />
    </ThemeProvider>
  );
}

/** Types into every open editor, so each has something to save. */
async function editAll(container: HTMLElement): Promise<void> {
  const editors = await waitFor(() => {
    const els = container.querySelectorAll(".cm-content");
    if (els.length !== TABS.length) throw new Error("editors not up yet");
    return [...els];
  });
  for (const el of editors) {
    const view = EditorView.findFromDOM(el as HTMLElement);
    if (!view) throw new Error("no editor view");
    act(() => {
      view.dispatch({ changes: { from: 4, insert: "!" }, userEvent: "input" });
    });
  }
}

describe("editor stack", () => {
  it("only the visible tab's editor is active, so leaving a tab saves it", async () => {
    const view = render(stack(1));
    await editAll(view.container);
    expect(written).toEqual([]);

    view.rerender(stack(2));
    await waitFor(() => expect(written).toEqual(["/a.ts"]));

    view.rerender(stack(1));
    await waitFor(() => expect(written).toEqual(["/a.ts", "/b.ts"]));
  });

  it("shows only the visible tab, and hides the rest from a screen reader", async () => {
    const view = render(stack(2));
    const editors = await waitFor(() => {
      const els = view.container.querySelectorAll(".cm-content");
      if (els.length !== TABS.length) throw new Error("editors not up yet");
      return [...els];
    });
    // Each editor's tab: the nearest box that says whether it is hidden.
    const tabs = editors.map((el) => el.closest("[aria-hidden]"));
    expect(tabs.map((t) => t?.getAttribute("aria-hidden"))).toEqual([
      "true",
      "false",
    ]);
    expect(tabs.map((t) => t?.classList.contains("invisible"))).toEqual([
      true,
      false,
    ]);
  });
});
