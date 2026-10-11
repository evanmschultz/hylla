// @vitest-environment jsdom

/**
 * A setting changed in one window reaches every window as an event. One that
 * carries no value (a key deleted, or a writer that sent nothing) must leave
 * every window drawn, at that setting's shipped value: a window that throws on
 * it draws nothing at all. Native commands answer through Tauri's own IPC
 * mock; the store, its events and the fonts hook are the real ones.
 */

import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const EVENT = "hylla://prefs-changed";

/** A person's own look: every font setting away from its shipped value. */
const SAVED: [string, unknown][] = [
  ["fontSettingsVersion", 1],
  ["fontSize", 11],
  ["codeFontWeight", "300"],
  ["boldStep", 200],
  ["terminalFontOverride", true],
  ["terminalFontSize", 16],
  ["editorFontOverride", true],
  ["editorFontSize", 14],
  ["surfaceFontSizes", { board: 14, sidebar: 13 }],
];

let rows: Map<string, unknown>;

beforeEach(() => {
  vi.resetModules();
  rows = new Map();
  mockWindows("main");
  mockIPC(
    (cmd, payload) => {
      const args = payload as { key?: string; value?: unknown };
      if (cmd === "hylla_app_store_entries") return [...rows];
      if (cmd === "hylla_app_store_get")
        return rows.get(args.key ?? "") ?? null;
      if (cmd === "hylla_app_store_set") rows.set(args.key ?? "", args.value);
      return null;
    },
    { shouldMockEvents: true },
  );
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("a settings change that carries no value", () => {
  it("leaves the window drawn, each font setting at its shipped value", async () => {
    rows = new Map(SAVED);
    const { usePreferencesStore } = await import("./preferences");
    const { useApplyFonts } = await import("./useApplyFonts");
    const { DEFAULT_PREFERENCES } = await import("./store");
    function Window() {
      useApplyFonts();
      return (
        <main data-font-surface="board">
          <p>The board</p>
        </main>
      );
    }
    await act(async () => {
      await usePreferencesStore.getState().init();
    });
    render(<Window />);
    expect(usePreferencesStore.getState().surfaceFontSizes).toEqual({
      board: 14,
      sidebar: 13,
    });

    for (const [key] of SAVED.slice(1)) {
      await act(async () => {
        await emit(EVENT, { key, value: null });
      });
    }
    const root = document.documentElement;
    const s = usePreferencesStore.getState();
    expect({
      drawn: screen.queryByText("The board") !== null,
      body: root.style.getPropertyValue("--fs-body"),
      bold: root.style.getPropertyValue("--weight-bold"),
      prefs: {
        fontSize: s.fontSize,
        codeFontWeight: s.codeFontWeight,
        boldStep: s.boldStep,
        terminalFontOverride: s.terminalFontOverride,
        terminalFontSize: s.terminalFontSize,
        editorFontOverride: s.editorFontOverride,
        editorFontSize: s.editorFontSize,
        surfaceFontSizes: s.surfaceFontSizes,
      },
    }).toEqual({
      drawn: true,
      body: `${DEFAULT_PREFERENCES.fontSize}px`,
      bold: String(
        Number(DEFAULT_PREFERENCES.codeFontWeight) +
          DEFAULT_PREFERENCES.boldStep,
      ),
      prefs: {
        fontSize: DEFAULT_PREFERENCES.fontSize,
        codeFontWeight: DEFAULT_PREFERENCES.codeFontWeight,
        boldStep: DEFAULT_PREFERENCES.boldStep,
        terminalFontOverride: DEFAULT_PREFERENCES.terminalFontOverride,
        terminalFontSize: DEFAULT_PREFERENCES.terminalFontSize,
        editorFontOverride: DEFAULT_PREFERENCES.editorFontOverride,
        editorFontSize: DEFAULT_PREFERENCES.editorFontSize,
        surfaceFontSizes: DEFAULT_PREFERENCES.surfaceFontSizes,
      },
    });
  });

  // Every setting a window hears, not only the fonts: each reads as a window
  // that loads with no saved value for it reads it.
  it("hands every listener what a load with nothing saved reads", async () => {
    const { loadPreferences, onPreferencesChange, PREF_KEYS } = await import(
      "./store"
    );
    const shipped = await loadPreferences();
    const heard: [string, unknown][] = [];
    const stop = await onPreferencesChange((key, value) =>
      heard.push([key, value]),
    );
    for (const key of Object.keys(PREF_KEYS)) {
      await emit(EVENT, { key, value: null });
    }
    stop();
    const fields = Object.values(PREF_KEYS);
    expect(heard).toEqual(fields.map((f) => [f, shipped[f]]));
    // Control: a declared value still arrives as it was written.
    const kept: unknown[] = [];
    const stop2 = await onPreferencesChange((_k, v) => kept.push(v));
    await emit(EVENT, { key: "fontSize", value: 13 });
    stop2();
    expect(kept).toEqual([13]);
  });
});
