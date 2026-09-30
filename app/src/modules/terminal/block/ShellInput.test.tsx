// @vitest-environment jsdom

import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const editor = vi.hoisted(() => ({
  placeholders: [] as string[],
}));

vi.mock("./lib/shellEditor", () => ({
  createShellEditor: (opts: { placeholderText: string }) => {
    editor.placeholders.push(opts.placeholderText);
    return {
      focus: () => {},
      destroy: () => {},
      setValue: () => {},
      getValue: () => "",
      setEditable: () => {},
      retheme: () => {},
      view: null,
    };
  },
}));
vi.mock("./lib/history", () => ({
  historyCommands: async () => [],
  historyList: async () => [],
  historyRecord: () => {},
  historySuggest: async () => [],
}));
vi.mock("../lib/useTerminalSession", () => ({
  clearLeafBlockSelection: () => {},
  getLeafDraft: () => "",
  leafGridSelection: () => null,
  setLeafDraft: () => {},
  setLeafInputActivity: () => {},
  setLeafInputFocus: () => {},
}));
vi.mock("@/modules/settings/preferences", () => {
  const state = { terminalFontFamily: "", terminalFontSize: 13 };
  const usePreferencesStore = (sel: (s: typeof state) => unknown) => sel(state);
  return { usePreferencesStore };
});
vi.mock("@/modules/settings/store", () => ({
  terminalBaseFontSize: (p: { terminalFontSize: number }) => p.terminalFontSize,
  terminalFontFamilyOf: (p: { terminalFontFamily: string }) =>
    p.terminalFontFamily,
}));

import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import ShellInput from "./ShellInput";

afterEach(() => {
  cleanup();
  editor.placeholders.length = 0;
});

describe("the block terminal's prompt", () => {
  it("never offers a switch to the AI chat", () => {
    expect(AI_CHAT_ON_THIS_BUILD).toBe(false);
    render(
      <ShellInput
        leafId={1}
        mode="prompt"
        focused
        themeKey="t"
        onSubmit={() => {}}
        onInterrupt={() => {}}
        getCwd={() => null}
      />,
    );
    // Control: the editor was built, so the placeholder below is the real one.
    expect(editor.placeholders).toHaveLength(1);
    expect(editor.placeholders[0]).toBe("Run a command  -  ↑ history");
    expect(editor.placeholders[0]).not.toMatch(/\bAI\b/);
  });
});
