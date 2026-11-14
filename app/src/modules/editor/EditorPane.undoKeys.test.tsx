// @vitest-environment jsdom

import { KeyboardBar } from "@/mobile/KeyboardKeysBar";
import { ThemeProvider } from "@/modules/theme";
import { EditorView } from "@codemirror/view";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { EditorPane } from "./EditorPane";

// The editor, its document, the theme and the keyboard bar run for real. Only
// the desktop answers, through Tauri's own IPC mock: the file in its reply
// shape, and nothing for every other read. Installed before any module loads:
// some listen for desktop events as they are imported.
function answer(cmd: string): unknown {
  return cmd === "fs_read_file"
    ? { kind: "text", content: "deep file", size: 9, mtime: 0, version: "v1" }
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
  // jsdom leaves this out; the keyboard bar asks it of the editor's surface.
  // It reads attributes only, never a selector: jsdom's selector engine
  // (dom-selector 8.3.2) asks this getter while it matches `:focus`, and a
  // selector query from inside it reuses that engine's half-built match,
  // which then throws "Cannot set properties of undefined (setting 'dir')".
  if (!("isContentEditable" in HTMLElement.prototype)) {
    Object.defineProperty(HTMLElement.prototype, "isContentEditable", {
      get(this: HTMLElement) {
        for (let el: Element | null = this; el; el = el.parentElement) {
          const value = el.getAttribute("contenteditable");
          if (value === "false") return false;
          if (value === "" || value === "true" || value === "plaintext-only")
            return true;
        }
        return false;
      },
    });
  }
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

const key = (name: string) =>
  screen.getByRole("button", { name }) as HTMLButtonElement;

describe("the editor's Undo and Redo keys", () => {
  it("are off until there is something to undo or redo", async () => {
    const { container } = render(
      <ThemeProvider>
        <KeyboardBar />
        <EditorPane path="/w/deep.txt" />
      </ThemeProvider>,
    );
    const content = await waitFor(() => {
      const el = container.querySelector(".cm-content");
      if (!(el instanceof HTMLElement)) throw new Error("editor not up yet");
      return el;
    });
    act(() => content.focus());

    // Nothing typed: neither key has anything to do.
    expect([key("Undo").disabled, key("Redo").disabled]).toEqual([true, true]);

    const view = EditorView.findFromDOM(content);
    if (!view) throw new Error("no editor view");
    act(() => {
      view.dispatch({ changes: { from: 9, insert: "X" }, userEvent: "input" });
    });
    await waitFor(() =>
      expect([key("Undo").disabled, key("Redo").disabled]).toEqual([
        false,
        true,
      ]),
    );

    fireEvent.click(key("Undo"));
    await waitFor(() =>
      expect([key("Undo").disabled, key("Redo").disabled]).toEqual([
        true,
        false,
      ]),
    );
    expect(view.state.doc.toString()).toBe("deep file");
  });
});

describe("the editor's Tab, Escape and Mod-ArrowRight keys", () => {
  /** The editor once its file is read, its caret at `at`. */
  async function editorAt(at: number) {
    const { container } = render(
      <ThemeProvider>
        <EditorPane path="/w/deep.txt" />
      </ThemeProvider>,
    );
    const content = await waitFor(() => {
      const el = container.querySelector(".cm-content");
      if (!(el instanceof HTMLElement)) throw new Error("editor not up yet");
      return el;
    });
    const view = EditorView.findFromDOM(content);
    if (!view) throw new Error("no editor view");
    act(() => {
      content.focus();
      view.dispatch({ selection: { anchor: at } });
    });
    return { content, view };
  }

  it("Tab indents the line", async () => {
    const { content, view } = await editorAt(9);
    const passedOn = fireEvent.keyDown(content, { key: "Tab", keyCode: 9 });
    expect(passedOn).toBe(false);
    expect(view.state.doc.toString()).toBe("  deep file");
  });

  it("Escape with nothing open does nothing and is passed on", async () => {
    const { content, view } = await editorAt(4);
    const passedOn = fireEvent.keyDown(content, {
      key: "Escape",
      keyCode: 27,
    });
    expect(passedOn).toBe(true);
    expect(view.state.doc.toString()).toBe("deep file");
    expect(view.state.selection.main.head).toBe(4);
  });

  it("Mod-ArrowRight moves the caret past the next word", async () => {
    const { content, view } = await editorAt(0);
    fireEvent.keyDown(content, {
      key: "ArrowRight",
      keyCode: 39,
      ctrlKey: true,
    });
    expect(view.state.doc.toString()).toBe("deep file");
    expect(view.state.selection.main.head).toBe(4);
  });
});

describe("the editor's one bar above the keyboard", () => {
  it("holds Save, Undo, Redo and Hide keyboard, each drawn as its mark", async () => {
    const { container } = render(
      <ThemeProvider>
        <KeyboardBar />
        <EditorPane path="/w/deep.txt" />
      </ThemeProvider>,
    );
    const content = await waitFor(() => {
      const el = container.querySelector(".cm-content");
      if (!(el instanceof HTMLElement)) throw new Error("editor not up yet");
      return el;
    });
    act(() => content.focus());

    const bar = screen.getByRole("toolbar", { name: "Keyboard keys" });
    const keys = [...bar.querySelectorAll("button")];
    expect(keys.map((k) => k.getAttribute("aria-label"))).toEqual([
      "Save",
      "Undo",
      "Redo",
      "Hide keyboard",
    ]);
    // A mark, not a word: the name is the button's, the drawing is an icon.
    for (const k of keys) {
      expect(k.textContent).toBe("");
      expect(k.querySelector("svg")).not.toBeNull();
    }
    // The bar names no file: its name and folder are at the top.
    expect(bar.textContent).not.toContain("deep.txt");
  });
});
