import { beforeEach, describe, expect, it, vi } from "vitest";

const disk = vi.hoisted(() => ({
  entries: [] as [string, unknown][],
  written: [] as [string, unknown][],
  listeners: [] as ((e: {
    payload: { key: string; value: unknown };
  }) => void)[],
}));

vi.mock("@tauri-apps/plugin-store", () => ({
  LazyStore: class {
    async set(key: string, value: unknown) {
      disk.written.push([key, value]);
    }
    async save() {}
    async entries() {
      return disk.entries;
    }
    async onChange() {
      return () => {};
    }
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async (_event: string, handler: (typeof disk.listeners)[number]) => {
    disk.listeners.push(handler);
    return () => {};
  },
}));
vi.mock("./settingsSheet", () => ({ isPhoneBuild: () => false }));

import { AUTO_SAVE_MODES, resolveAutoSaveMode } from "./autoSaveMode";
import {
  DEFAULT_PREFERENCES,
  loadPreferences,
  onPreferencesChange,
  setEditorAutoSaveMode,
} from "./store";

beforeEach(() => {
  disk.entries = [];
  disk.written = [];
  disk.listeners = [];
});

describe("auto save mode", () => {
  it("is off by default", () => {
    expect(DEFAULT_PREFERENCES.editorAutoSaveMode).toBe("off");
  });

  it("a stored mode wins over the old switch", () => {
    expect(resolveAutoSaveMode("onWindowChange", true)).toBe("onWindowChange");
    expect(resolveAutoSaveMode("off", true)).toBe("off");
  });

  it("an unknown stored mode falls back to the old switch", () => {
    expect(resolveAutoSaveMode("sometimes", true)).toBe("afterDelay");
    expect(resolveAutoSaveMode(42, false)).toBe("off");
  });

  it("an old store holding true loads as afterDelay", async () => {
    disk.entries = [["editorAutoSave", true]];
    expect((await loadPreferences()).editorAutoSaveMode).toBe("afterDelay");
  });

  it("an old store holding false loads as off", async () => {
    disk.entries = [["editorAutoSave", false]];
    expect((await loadPreferences()).editorAutoSaveMode).toBe("off");
  });

  it("a store with neither key loads as off", async () => {
    expect((await loadPreferences()).editorAutoSaveMode).toBe("off");
  });

  it("a store with both keys loads the new one", async () => {
    disk.entries = [
      ["editorAutoSave", true],
      ["editorAutoSaveMode", "onFocusChange"],
    ];
    expect((await loadPreferences()).editorAutoSaveMode).toBe("onFocusChange");
  });

  it("refuses an unknown mode and writes nothing", async () => {
    await expect(setEditorAutoSaveMode("sometimes" as never)).rejects.toThrow(
      "unknown auto save mode: sometimes",
    );
    expect(disk.written).toHaveLength(0);
  });

  it("mirrors the old boolean so an older build reads the same mode", async () => {
    for (const mode of AUTO_SAVE_MODES) {
      disk.written = [];
      await setEditorAutoSaveMode(mode);
      const stored = new Map(disk.written);
      expect(stored.get("editorAutoSaveMode")).toBe(mode);
      expect(stored.get("editorAutoSave")).toBe(mode === "afterDelay");
      // An old build knows only the boolean; this build reads the mode back.
      const oldBuildMode = resolveAutoSaveMode(
        undefined,
        stored.get("editorAutoSave"),
      );
      expect(oldBuildMode === "afterDelay").toBe(mode === "afterDelay");
      disk.entries = [...disk.written];
      expect((await loadPreferences()).editorAutoSaveMode).toBe(mode);
    }
  });

  it("a change made in another window reaches this one", async () => {
    const cb = vi.fn();
    await onPreferencesChange(cb);
    for (const listener of disk.listeners) {
      listener({
        payload: { key: "editorAutoSaveMode", value: "onFocusChange" },
      });
      listener({ payload: { key: "editorAutoSave", value: true } });
    }
    expect(cb.mock.calls).toEqual([["editorAutoSaveMode", "onFocusChange"]]);
  });
});
