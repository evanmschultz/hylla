// @vitest-environment jsdom

import { EditorView } from "@codemirror/view";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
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
import { KeyboardBar } from "@/mobile/KeyboardKeysBar";
import { ThemeProvider } from "@/modules/theme";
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
  // jsdom's selector engine (dom-selector 8.3.2) throws "Cannot set
  // properties of undefined (setting 'dir')" when CodeMirror's measure pass
  // asks for a computed style. jsdom lays nothing out, so that pass reads
  // nothing this test is about; the element's own style stands in.
  const computed = window.getComputedStyle.bind(window);
  window.getComputedStyle = (el, pseudo) => {
    try {
      return computed(el, pseudo);
    } catch (e) {
      if (!(e instanceof TypeError && /'dir'/.test(e.message))) throw e;
      return (el as HTMLElement).style;
    }
  };
  // jsdom leaves this out; the keyboard bar asks it of the editor's surface.
  if (!("isContentEditable" in HTMLElement.prototype)) {
    Object.defineProperty(HTMLElement.prototype, "isContentEditable", {
      get(this: HTMLElement) {
        return this.closest("[contenteditable=true]") !== null;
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
