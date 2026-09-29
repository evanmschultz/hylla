// @vitest-environment jsdom

import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const doc = vi.hoisted(() => ({ save: vi.fn(async () => true) }));
const inline = vi.hoisted(() => ({
  getPrefs: null as null | (() => { enabled: boolean; provider: string }),
}));

vi.mock("./lib/useDocument", () => ({
  FORCE_READ_LIMIT: 1,
  useDocument: () => ({
    doc: { status: "ready", content: "x", size: 1, mtime: 0 },
    dirty: true,
    needsSave: () => true,
    onChange: () => {},
    save: doc.save,
    reload: () => false,
    adoptDiskText: () => "x",
    openAnyway: () => {},
  }),
}));
vi.mock("@uiw/react-codemirror", () => ({
  default: () => <textarea data-testid="cm" />,
}));
vi.mock("@/modules/settings/preferences", () => {
  const state = {
    editorAutoSaveMode: "onFocusChange",
    editorFormatOnSave: false,
    autocompleteProvider: "ollama",
    // A saved "on" from before the chat was switched off.
    autocompleteEnabled: true,
    autocompleteTrigger: "auto",
    customEndpoints: [],
    ollamaModelId: "qwen",
    vimMode: false,
    editorWordWrap: false,
  };
  const usePreferencesStore = (sel: (s: typeof state) => unknown) => sel(state);
  usePreferencesStore.getState = () => state;
  usePreferencesStore.subscribe = () => () => {};
  return { usePreferencesStore };
});
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => false,
}));
vi.mock("@/modules/settings/store", () => ({
  onKeysChanged: async () => () => {},
}));
vi.mock("@/modules/ai/config", () => ({
  endpointIdFromCompatModel: () => null,
}));
vi.mock("@/modules/ai/lib/keyring", () => ({
  getCustomEndpointKey: async () => null,
  getKey: async () => null,
  reportKeyringError: () => {},
}));
vi.mock("@/modules/lsp", () => ({
  lspFormatDocument: async () => "done",
  useLspExtension: () => null,
}));
vi.mock("@replit/codemirror-vim", () => ({ vim: () => [] }));
vi.mock("@tauri-apps/api/core", () => ({ convertFileSrc: (p: string) => p }));
vi.mock("./lib/autocomplete/inlineExtension", () => ({
  inlineCompletion: (opts: { getPrefs: typeof inline.getPrefs }) => {
    inline.getPrefs = opts.getPrefs;
    return [];
  },
  triggerInlineCompletion: () => {},
}));
vi.mock("./lib/diagnosticsReporter", () => ({ diagnosticsReporter: () => [] }));
vi.mock("./lib/drafts", () => ({
  useEditorDraft: () => ({ note: () => {}, offer: null }),
}));
vi.mock("./lib/extensions", () => {
  const compartment = { of: () => [], reconfigure: () => ({}) };
  return {
    buildSharedExtensions: () => [],
    DEFAULT_INDENT: [],
    indentCompartment: compartment,
    indentExtension: () => [],
    languageCompartment: compartment,
    lspCompartment: compartment,
    vimCompartment: compartment,
    wrapCompartment: compartment,
  };
});
vi.mock("./lib/externalFormat", () => ({
  applyFormattedContent: () => {},
  readFileText: async () => null,
  resolveFormatter: () => "lsp",
  runExternalFormatter: async () => null,
}));
vi.mock("./lib/languageResolver", () => ({
  resolveLanguage: async () => null,
}));
vi.mock("./lib/useEditorThemeExt", () => ({ useEditorThemeExt: () => [] }));
vi.mock("./lib/vim", () => ({
  initVimGlobals: () => {},
  vimHandlersExtension: () => [],
}));

import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import { EditorPane } from "./EditorPane";

function Screen({ active }: { active: boolean }) {
  return (
    <>
      <EditorPane path="/a.ts" active={active} />
      <button type="button" data-testid="elsewhere" />
    </>
  );
}

afterEach(() => {
  cleanup();
  doc.save.mockClear();
});

describe("editor pane, save when you leave the editor", () => {
  it("focus leaving the editor saves the file", async () => {
    const view = render(<Screen active />);
    (view.getByTestId("cm") as HTMLTextAreaElement).focus();
    expect(doc.save).not.toHaveBeenCalled();
    (view.getByTestId("elsewhere") as HTMLButtonElement).focus();
    await waitFor(() => expect(doc.save).toHaveBeenCalledTimes(1));
  });

  it("switching away from its tab saves the file", async () => {
    const view = render(<Screen active />);
    expect(doc.save).not.toHaveBeenCalled();
    view.rerender(<Screen active={false} />);
    await waitFor(() => expect(doc.save).toHaveBeenCalledTimes(1));
  });
});

// AI autocomplete calls a model straight from the chat's keys, so it is off
// wherever the chat is, whatever an older saved setting says.
describe("editor pane, AI autocomplete", () => {
  it("stays off even when a saved setting says on", () => {
    expect(AI_CHAT_ON_THIS_BUILD).toBe(false);
    render(<Screen active />);
    const prefs = inline.getPrefs?.();
    // Control: the pane handed its real settings to the extension.
    expect(prefs?.provider).toBe("ollama");
    expect(prefs?.enabled).toBe(false);
  });
});
