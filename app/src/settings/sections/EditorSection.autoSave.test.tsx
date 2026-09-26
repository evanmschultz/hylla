// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

const prefs = vi.hoisted(() => ({ mode: "off", delay: 1000 }));
const setMode = vi.hoisted(() => vi.fn(async () => {}));
const setDelay = vi.hoisted(() => vi.fn(async () => {}));

vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (
    selector: (s: {
      editorAutoSaveMode: string;
      editorAutoSaveDelay: number;
      shortcuts: object;
    }) => unknown,
  ) =>
    selector({
      editorAutoSaveMode: prefs.mode,
      editorAutoSaveDelay: prefs.delay,
      shortcuts: {},
    }),
}));
vi.mock("@/modules/settings/store", async (importOriginal) => ({
  ...(await importOriginal<object>()),
  setEditorAutoSaveMode: setMode,
  setEditorAutoSaveDelay: setDelay,
}));
vi.mock("@/settings/components/LspServersGroup", () => ({
  LspServersGroup: () => null,
}));
vi.mock("@tauri-apps/plugin-store", () => ({
  LazyStore: class {
    async set() {}
    async save() {}
    async entries() {
      return [];
    }
    async onChange() {
      return () => {};
    }
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));

import { AUTO_SAVE_MODES } from "@/modules/settings/autoSaveMode";
import { AutoSaveSettings } from "@/settings/sections/EditorSection";

beforeAll(() => {
  // jsdom lacks these; Radix Select calls them when its list opens.
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  cleanup();
  prefs.mode = "off";
  setMode.mockClear();
});

function openModes() {
  render(<AutoSaveSettings />);
  fireEvent.keyDown(screen.getByRole("combobox", { name: "Auto save" }), {
    key: "ArrowDown",
  });
  return within(screen.getByRole("listbox")).getAllByRole("option");
}

describe("auto save settings", () => {
  it("the dropdown offers all four modes, with short labels", () => {
    const options = openModes();
    expect(options.map((o) => o.textContent)).toEqual([
      "Off",
      "After a short wait",
      "When you leave the editor",
      "When you leave the app",
    ]);
    expect(options).toHaveLength(AUTO_SAVE_MODES.length);
  });

  it("picking a mode stores it", () => {
    const options = openModes();
    fireEvent.click(options[2]);
    expect(setMode).toHaveBeenCalledWith("onFocusChange");
  });

  it("names the save shortcut", () => {
    render(<AutoSaveSettings />);
    expect(screen.getByText(/When to save without .+S\./)).toBeTruthy();
  });

  it("shows the wait time only for afterDelay, in seconds", () => {
    for (const mode of AUTO_SAVE_MODES) {
      prefs.mode = mode;
      render(<AutoSaveSettings />);
      const wait = screen.queryByLabelText("Wait time in seconds");
      expect(wait !== null, mode).toBe(mode === "afterDelay");
      if (wait) expect((wait as HTMLInputElement).value).toBe("1");
      cleanup();
    }
  });

  it("a wait typed in seconds is stored in milliseconds", () => {
    prefs.mode = "afterDelay";
    render(<AutoSaveSettings />);
    const wait = screen.getByLabelText("Wait time in seconds");
    fireEvent.change(wait, { target: { value: "2.5" } });
    fireEvent.blur(wait);
    expect(setDelay).toHaveBeenCalledWith(2500);
  });
});
