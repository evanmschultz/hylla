// @vitest-environment jsdom

import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const doc = vi.hoisted(() => ({ save: vi.fn(async () => true) }));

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
  inlineCompletion: () => [],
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
