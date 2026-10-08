// @vitest-environment jsdom

import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { act, cleanup, render, waitFor } from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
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
import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { ThemeProvider } from "@/modules/theme";
import { EditorPane, type EditorPaneHandle } from "./EditorPane";
import {
  inlineCompletion,
  triggerInlineCompletion,
} from "./lib/autocomplete/inlineExtension";

// The editor, its document, its autocomplete and the settings store run for
// real. Only the desktop answers, through Tauri's own IPC mock, in its reply
// shapes. Installed before any module loads: some listen for desktop events
// as they are imported.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

// Every completion autocomplete asks a model for. The AI SDK's own call runs;
// it is only watched. A request then never leaves the app on this build: the
// model route refuses it before the network, so the ask is the observable.
const modelAsks = vi.hoisted(() => ({ prompts: [] as unknown[] }));
vi.mock("ai", async (importOriginal) => {
  const real = await importOriginal<typeof import("ai")>();
  const generateText: typeof real.generateText = (options) => {
    modelAsks.prompts.push(options.prompt);
    return real.generateText(options);
  };
  return { ...real, generateText };
});

/** Every file the desktop was asked to write, in order. */
let written: string[];
/** Every command the app sent the desktop, in order. */
let sent: string[];

const before = usePreferencesStore.getState();

/** A local model server nothing listens on: only the request is looked at. */
const MODEL_URL = "http://127.0.0.1:9/v1";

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

beforeEach(() => {
  written = [];
  sent = [];
  modelAsks.prompts = [];
  usePreferencesStore.setState({
    editorAutoSaveMode: "onFocusChange",
    editorFormatOnSave: false,
    // A saved "on" from before the chat was switched off, for a model on this
    // machine that needs no key.
    autocompleteEnabled: true,
    autocompleteProvider: "lmstudio",
    autocompleteTrigger: "auto",
    lmstudioBaseURL: MODEL_URL,
    lmstudioModelId: "qwen",
  });
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      sent.push(cmd);
      switch (cmd) {
        case "fs_read_file":
          return {
            kind: "text",
            content: "const x = 1;",
            size: 12,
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
  usePreferencesStore.setState(before);
  vi.restoreAllMocks();
});

function Screen({
  active,
  handle,
}: {
  active: boolean;
  handle?: React.Ref<EditorPaneHandle>;
}) {
  return (
    <ThemeProvider>
      <EditorPane ref={handle} path="/a.ts" active={active} />
      <button type="button" data-testid="elsewhere" />
    </ThemeProvider>
  );
}

/** The editor once its file is read, with one character typed into it. */
async function typedInto(container: HTMLElement): Promise<HTMLElement> {
  const content = await waitFor(() => {
    const el = container.querySelector(".cm-content");
    if (!(el instanceof HTMLElement)) throw new Error("editor not up yet");
    return el;
  });
  const view = EditorView.findFromDOM(content);
  if (!view) throw new Error("no editor view");
  act(() => {
    view.dispatch({
      changes: { from: view.state.doc.length, insert: "\n" },
      selection: { anchor: view.state.doc.length + 1 },
      userEvent: "input",
    });
  });
  return content;
}

describe("editor pane, save when you leave the editor", () => {
  it("focus leaving the editor saves the file", async () => {
    const view = render(<Screen active />);
    const content = await typedInto(view.container);
    act(() => content.focus());
    expect(written).toEqual([]);
    act(() => (view.getByTestId("elsewhere") as HTMLButtonElement).focus());
    await waitFor(() => expect(written).toEqual(["/a.ts"]));
  });

  it("switching away from its tab saves the file", async () => {
    const view = render(<Screen active />);
    await typedInto(view.container);
    expect(written).toEqual([]);
    view.rerender(<Screen active={false} />);
    await waitFor(() => expect(written).toEqual(["/a.ts"]));
  });

  it("a file with nothing to save writes nothing when focus leaves", async () => {
    const view = render(<Screen active />);
    const content = await waitFor(() => {
      const el = view.container.querySelector(".cm-content");
      if (!(el instanceof HTMLElement)) throw new Error("editor not up yet");
      return el;
    });
    act(() => content.focus());
    act(() => (view.getByTestId("elsewhere") as HTMLButtonElement).focus());
    view.rerender(<Screen active={false} />);
    await new Promise((r) => setTimeout(r, 20));
    expect(written).toEqual([]);
  });
});

// AI autocomplete calls a model straight from the chat's keys, so it is off
// wherever the chat is, whatever an older saved setting says.
describe("editor pane, AI autocomplete", () => {
  it("control: the same autocomplete, switched on, asks the model", async () => {
    const view = new EditorView({
      parent: document.body,
      state: EditorState.create({
        doc: "const x = 1;\n",
        selection: { anchor: 13 },
        extensions: inlineCompletion({
          getPrefs: () => ({
            enabled: true,
            trigger: "auto",
            provider: "lmstudio",
            modelId: "qwen",
            apiKey: null,
            lmstudioBaseURL: MODEL_URL,
          }),
          getPath: () => "/a.ts",
          getLanguage: () => "ts",
        }),
      }),
    });
    try {
      triggerInlineCompletion(view);
      await waitFor(() => expect(modelAsks.prompts).toHaveLength(1));
      expect(String(modelAsks.prompts[0])).toContain("const x = 1;");
    } finally {
      view.destroy();
    }
  });

  it("stays off even when a saved setting says on", async () => {
    expect(AI_CHAT_ON_THIS_BUILD).toBe(false);
    const handle = createRef<EditorPaneHandle>();
    const view = render(<Screen active handle={handle} />);
    await typedInto(view.container);
    act(() => handle.current?.triggerAiComplete());
    // Past the typing pause after which a suggestion would be asked for.
    await new Promise((r) => setTimeout(r, 450));
    expect(modelAsks.prompts).toEqual([]);
    expect(sent).not.toContain("ai_http_stream");
  });
});
