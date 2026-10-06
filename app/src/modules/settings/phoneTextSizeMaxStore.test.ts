import { beforeEach, describe, expect, it, vi } from "vitest";

const disk = vi.hoisted(() => ({
  entries: [] as [string, unknown][],
  written: [] as [string, unknown][],
  listener: null as null | ((e: { payload: unknown }) => void),
}));

vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async set(key: string, value: unknown) {
      disk.written.push([key, value]);
    },
    async save() {},
    async entries() {
      return disk.entries;
    },
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async (_: string, payload: unknown) => disk.listener?.({ payload }),
  listen: async (_: string, cb: (e: { payload: unknown }) => void) => {
    disk.listener = cb;
    return () => {};
  },
}));
vi.mock("./settingsSheet", () => ({ isPhoneBuild: () => true }));

beforeEach(() => {
  disk.entries = [["fontSettingsVersion", 1]];
  disk.written = [];
  disk.listener = null;
});

describe("the phone's largest text size is a stored setting", () => {
  it("ships at extra-extra-extra-large", async () => {
    const store = await import("./store");
    expect(store.DEFAULT_PREFERENCES.phoneTextSizeMax).toBe(
      "extra-extra-extra-large",
    );
    const prefs = await store.loadPreferences();
    expect(prefs.phoneTextSizeMax).toBe("extra-extra-extra-large");
    expect(prefs.phoneTextSizeMaxFault).toBeNull();
  });

  it("loads the stored size", async () => {
    disk.entries.push(["phone.text_size_max", "accessibility-large"]);
    const store = await import("./store");
    const prefs = await store.loadPreferences();
    expect(prefs.phoneTextSizeMax).toBe("accessibility-large");
  });

  it("a stored value that is no iOS size is reported, and the shipped size runs", async () => {
    disk.entries.push(["phone.text_size_max", 53]);
    const store = await import("./store");
    const prefs = await store.loadPreferences();
    expect(prefs.phoneTextSizeMax).toBe("extra-extra-extra-large");
    expect(prefs.phoneTextSizeMaxFault).toContain("phone.text_size_max is 53");
  });

  it("saves a size and every window hears it", async () => {
    const store = await import("./store");
    const heard: [string, unknown][] = [];
    await store.onPreferencesChange((k, v) => heard.push([k, v]));
    await store.setPhoneTextSizeMax("accessibility-medium");
    expect(disk.written).toEqual([
      ["phone.text_size_max", "accessibility-medium"],
    ]);
    expect(heard).toEqual([["phoneTextSizeMax", "accessibility-medium"]]);
  });

  it("refuses, and stores nothing, for a value that is no iOS size", async () => {
    const store = await import("./store");
    await expect(store.setPhoneTextSizeMax("huge" as never)).rejects.toThrow(
      "phone.text_size_max",
    );
    expect(disk.written).toEqual([]);
  });
});
