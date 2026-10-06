// @vitest-environment jsdom

/**
 * The auto save mode as the settings store keeps it. Native commands answer
 * through Tauri's own IPC mock, the boundary the store reaches the desktop by;
 * the store, its keys and its events are the real ones.
 */

import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  AUTO_SAVE_MODE_DEFAULT,
  AUTO_SAVE_MODES,
  resolveAutoSaveMode,
} from "./autoSaveMode";
import {
  DEFAULT_PREFERENCES,
  loadPreferences,
  onPreferencesChange,
  setEditorAutoSaveMode,
} from "./store";

/** The settings store's rows on the desktop, and every write it took. */
let rows = new Map<string, unknown>();
let written: [string, unknown][] = [];

beforeEach(() => {
  rows = new Map();
  written = [];
  mockWindows("main");
  mockIPC(
    (cmd, payload) => {
      const args = payload as { store?: string; key?: string; value?: unknown };
      if (args.store !== undefined && args.store !== "settings") return null;
      if (cmd === "hylla_app_store_entries") return [...rows];
      if (cmd === "hylla_app_store_get")
        return rows.get(args.key ?? "") ?? null;
      if (cmd === "hylla_app_store_set") {
        written.push([args.key ?? "", args.value]);
        rows.set(args.key ?? "", args.value);
        return null;
      }
      return null;
    },
    { shouldMockEvents: true },
  );
});

afterEach(async () => {
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("auto save mode", () => {
  it("saves on editor leave by default (DL-461)", () => {
    expect(AUTO_SAVE_MODE_DEFAULT).toBe("onFocusChange");
    expect(DEFAULT_PREFERENCES.editorAutoSaveMode).toBe("onFocusChange");
  });

  it("a fresh install, with neither key, saves on editor leave", async () => {
    expect((await loadPreferences()).editorAutoSaveMode).toBe("onFocusChange");
  });

  it("a mode the user chose is kept, off included", async () => {
    for (const mode of AUTO_SAVE_MODES) {
      rows = new Map([["editorAutoSaveMode", mode]]);
      expect((await loadPreferences()).editorAutoSaveMode, mode).toBe(mode);
    }
  });

  it("a stored mode wins over the old switch", () => {
    expect(resolveAutoSaveMode("onWindowChange", true)).toBe("onWindowChange");
    expect(resolveAutoSaveMode("off", true)).toBe("off");
  });

  it("the old switch is a choice too: on loads as afterDelay, off as off", async () => {
    rows = new Map([["editorAutoSave", true]]);
    expect((await loadPreferences()).editorAutoSaveMode).toBe("afterDelay");
    rows = new Map([["editorAutoSave", false]]);
    expect((await loadPreferences()).editorAutoSaveMode).toBe("off");
  });

  it("an unknown stored mode falls back to the old switch, then the default", () => {
    expect(resolveAutoSaveMode("sometimes", true)).toBe("afterDelay");
    expect(resolveAutoSaveMode("sometimes", false)).toBe("off");
    expect(resolveAutoSaveMode(42, undefined)).toBe("onFocusChange");
  });

  it("a store with both keys loads the new one", async () => {
    rows = new Map<string, unknown>([
      ["editorAutoSave", true],
      ["editorAutoSaveMode", "onFocusChange"],
    ]);
    expect((await loadPreferences()).editorAutoSaveMode).toBe("onFocusChange");
  });

  it("refuses an unknown mode and writes nothing", async () => {
    await expect(setEditorAutoSaveMode("sometimes" as never)).rejects.toThrow(
      "unknown auto save mode: sometimes",
    );
    expect(written).toHaveLength(0);
  });

  it("mirrors the old boolean so an older build reads the same mode", async () => {
    for (const mode of AUTO_SAVE_MODES) {
      rows = new Map();
      written = [];
      await setEditorAutoSaveMode(mode);
      const stored = new Map(written);
      expect(stored.get("editorAutoSaveMode")).toBe(mode);
      expect(stored.get("editorAutoSave")).toBe(mode === "afterDelay");
      // An old build knows only the boolean; this build reads the mode back.
      const oldBuildMode = resolveAutoSaveMode(
        undefined,
        stored.get("editorAutoSave"),
      );
      expect(oldBuildMode === "afterDelay").toBe(mode === "afterDelay");
      expect((await loadPreferences()).editorAutoSaveMode).toBe(mode);
    }
  });

  it("a change made in another window reaches this one", async () => {
    const cb = vi.fn();
    const stop = await onPreferencesChange(cb);
    const event = "hylla://prefs-changed";
    await emit(event, { key: "editorAutoSaveMode", value: "onFocusChange" });
    await emit(event, { key: "editorAutoSave", value: true });
    stop();
    expect(cb.mock.calls).toEqual([["editorAutoSaveMode", "onFocusChange"]]);
  });
});
